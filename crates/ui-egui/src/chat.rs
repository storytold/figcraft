//! The Agent tab: the conversation with the agent, filling the left panel.
//!
//! The panel owns the worker thread ([`figcraft_agent::Worker`]); every tool call the model asks
//! for goes to the UI thread through the bridge ([`Chat::take_bridge_calls`]) and runs like a
//! control request, so the agent and an external MCP client behave the same.
//!
//! Connecting is one step: pick a subscription the person already signed in to in its own tool
//! (Claude Code, Codex, OpenCode), or paste an API key; the model list and a sensible model come
//! from the provider. Endpoints, limits and prices stay under Advanced.

use crate::controls::EditorUi as _;
use craft_ui::contract::{Props as _, Show as _};
use craft_ui::display::{Spinner, SpinnerSize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use craft_agent::Status as CliStatus;
use egui::{Align, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use figcraft_agent::bridge::{self, Bridge};
use figcraft_agent::config::Reasoning;
use figcraft_agent::{AGENT_NAME, AgentsFile, ApiKind, ChatEvent, PRESETS, Provider, SUBSCRIPTIONS, StepSummary, StepTitle, Usage, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest, RequestGate, RequestState};
use crate::i18n::{tr, trf, trn};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, PAD};
use crate::{FigApp, a11y, icons};

/// One line of the conversation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Entry {
    /// Just before a request sent in Developer Mode (not drawn): Try again sends it read-only too,
    /// also from a conversation read back from disk.
    ReadOnly,
    User(String),
    Assistant(String),
    Tool {
        title: String,
        /// Structured step title captured with tool arguments so rendering translates it on demand.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step_title: Option<StepTitle>,
        /// Legacy human-readable label fallback from older saved chats.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        label: String,
        /// Plain-text summary fallback for older saved chats and older builds.
        #[serde(default)]
        summary: String,
        /// Structured tool-result summary so rendering translates it on demand.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step_summary: Option<StepSummary>,
        /// Raw command and output kept for the expandable Details view.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        raw: String,
        state: ToolState,
        /// The layers this step added or changed (its own changes, not the layers around them).
        #[serde(default)]
        layers: Vec<u64>,
    },
    Note(String),
    /// A turn that failed (network, provider, sign-in), shown with a way to fix the connection.
    Error(String),
    /// What the person attached to the request after it: layers (clickable, to select them again)
    /// and the names of images.
    Refs {
        layers: Vec<LayerRef>,
        images: Vec<String>,
        /// Skills attached with `/`.
        #[serde(default)]
        skills: Vec<String>,
    },
    /// How long an answer took and the tokens it used.
    Stats {
        secs: u64,
        tokens: u64,
    },
    /// What an answer changed on the canvas, after it: the layers, and the undo steps it took.
    Changes {
        layers: Vec<u64>,
        steps: usize,
        /// The undo depth right after the answer; undoing it is offered only while nothing else
        /// was done since.
        depth: usize,
        #[serde(default)]
        undone: bool,
        /// Made in this run of the app (undo history is not kept across launches).
        #[serde(skip)]
        live: bool,
    },
    /// Assets the agent offered to export (Developer Mode): written only when the person clicks
    /// Export, through the Inspect tab's own export.
    Exports {
        assets: Vec<figcraft_agent::readonly::OfferedAsset>,
        /// The open file the list was made from (its uid in this run of the app): Export works
        /// only while that file is in front. A list read back from disk has none, so its source
        /// can't be told from another file of the same name: it is offered afresh before export.
        #[serde(skip)]
        document: Option<u64>,
        /// The files the list stands for, as the person saw it: each layer, file name and
        /// setting. Export writes exactly these, or nothing ([`bind_offers`]).
        #[serde(skip)]
        jobs: Option<Vec<OfferedJob>>,
        /// The layers the files are worked out from, in [`offer_ids`] order: those the agent's
        /// offer looked in (the ids it passed, or the selection then), not only the assets it
        /// found. Kept as they were when a refresh lists more, so the card, a refresh and the
        /// export walk the same layers in the same order (and number repeated names alike).
        #[serde(skip)]
        roots: Vec<u64>,
    },
    /// Code the agent read with `inspect.code` (Developer Mode), whole, as Inspect generated it.
    Code {
        language: String,
        code: String,
    },
}

/// A layer attached to a request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerRef {
    pub id: u64,
    pub name: String,
}

/// A skill open in the editor. `file`: the person's skill it replaces (none for a new one).
#[derive(Clone, Debug, Default)]
struct SkillDraft {
    name: String,
    description: String,
    body: String,
    file: Option<PathBuf>,
    /// A built-in skill, shown read-only until copied.
    builtin: bool,
}

/// A layer offered for the @ being typed.
#[derive(Clone, Debug)]
pub struct MentionHit {
    pub layer: LayerRef,
    pub icon: icons::Icon,
    /// What it is ("Component", "Page"…), shown beside its name.
    pub kind: &'static str,
}

/// What the selection is, for the suggestions above the composer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelKind {
    #[default]
    None,
    Text,
    Component,
    Instance,
    Frame,
    Other,
}

/// An image attached to the next request.
pub struct Attachment {
    pub name: String,
    pub image: figcraft_agent::neutral::Image,
    /// Original byte count, before scaling and converting to PNG for the model.
    source_bytes: u64,
    thumb: Option<egui::TextureHandle>,
}

/// Another conversation kept for this document.
pub struct PastChat {
    pub key: String,
    pub title: String,
    pub current: bool,
}

/// At most this many images go with one request.
const MAX_IMAGES: usize = 6;
/// The longest side an attached image is scaled down to (what vision models read at full detail).
const IMAGE_SIDE: u32 = 1568;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolState {
    Running,
    Ok,
    Failed,
}

/// Something the panel asks the app to do after drawing (it needs the whole `FigApp`).
pub enum Action {
    Send,
    /// Send this text (a suggestion) as the request.
    SendText(String),
    /// Send this text as a request that edits the selection in place: one version, whatever the
    /// Versions setting says (the tone dial's rewrite).
    SendInPlace(String),
    Stop,
    /// Undo, or redo, the canvas changes of the answer at this entry.
    UndoChanges(usize),
    RedoChanges(usize),
    /// Select these layers and bring them into view.
    ShowLayers(Vec<u64>),
    NewChat,
    OpenSettings,
    CloseSettings,
    FetchModels,
    ToggleAuto,
    CycleVariants,
    Allow(usize),
    Deny(usize),
    /// Connect a subscription (an installed command-line agent).
    ConnectCli(ApiKind),
    /// Check the installed programs again.
    RefreshCli,
    /// Connect the API-key preset with this index, using the key typed on its card.
    ConnectKey(usize),
    /// Make the provider with this index the one requests go to.
    Use(usize),
    /// Choose this model on the active provider.
    UseModel(String),
    /// Choose this model and thinking / reasoning level on the active provider.
    UseModelReasoning(String, Reasoning),
    Remove(usize),
    /// Select this layer on the canvas (a chip was clicked).
    SelectLayer(u64),
    /// Leave this selected layer out of the next request.
    Exclude(u64),
    /// Take a layer named with @ off the next request.
    Unmention(u64),
    /// Put the layer offered for the @ being typed into the request.
    Mention(usize),
    /// Rebuild the attached screenshot as editable layers.
    Rebuild,
    /// Rename the layers going with the request from their content (`object.renameFromContent`).
    RenameLayers,
    /// Draw this description as an editable icon or vector (`vector.generate`).
    GenerateVector(String),
    /// Attach the skill offered at this index for the `/` being typed.
    PickSkill(usize),
    /// Take an attached skill off the next request.
    Unskill(String),
    OpenSkills,
    /// Turn the screenshot check after every answer that changed the canvas on or off.
    ToggleReview,
    /// Export the assets the agent offered at this entry.
    ExportAssets(usize),

    RemoveImage(usize),
    PasteImage,
    AttachRender,
    CopyText(String),
    /// Put the last request back in the composer.
    EditLast,
    /// Send the request the error at this entry failed again.
    Retry(usize),
    Unqueue(usize),
    OpenChat(String),
    DeleteChat(String),
}

struct Approval {
    /// The call's id, so its card goes when the call stops waiting.
    id: String,
    reason: String,
    name: String,
    args: Value,
    reply: Sender<bool>,
}

/// A tool call's answer on its way back to the agent thread.
/// A tool call's answer on its way back to the agent thread, with whether the call is still
/// wanted and the gate of the request the window runs for it.
type ReplyForward = (Receiver<ControlReply>, Sender<Result<Value, String>>, Option<craft_agent::Wanted>, RequestGate);

/// A model list being fetched: the provider it belongs to and the thread's answer.
/// A model list being fetched: the connection's row, what identified it then (a row removed
/// meanwhile moves the others up), and the answer on its way.
type ModelFetch = (usize, String, Receiver<Result<figcraft_agent::ModelCatalog, String>>);

/// What identifies a connection for a model list: its kind, address and name.
fn fetch_identity(p: &Provider) -> String {
    format!("{:?}|{}|{}", p.kind, p.base_url, p.name)
}

/// A request as it was sent, so Try again sends it the same way (its images and the instructions
/// the person did not type included).
#[derive(Clone)]
pub(crate) struct SentRequest {
    text: String,
    hidden: String,
    skills: Vec<String>,
    image_names: Vec<String>,
    images: Vec<figcraft_agent::neutral::Image>,
    /// It went as one version, whatever the Versions setting says (an edit in place).
    one_version: bool,
    /// Its [`Entry::User`] and the conversation it is in: Try again on another request's error
    /// doesn't send this one.
    at: usize,
    conv: Option<String>,
}

/// An API-key connection being tried: the preset, and the provider with its model list once the
/// endpoint answered.
type KeyTrial = (usize, Receiver<Result<Provider, String>>);

/// The installed command-line agents, as last checked.
type CliCheck = Receiver<Vec<(ApiKind, CliStatus)>>;

/// The prompts offered on an empty conversation.
const SUGGESTIONS: &[&str] = &[
    crate::i18n::tr_noop("Design a sign-in screen for a mobile app"),
    crate::i18n::tr_noop("Make a pricing section with three plans"),
    crate::i18n::tr_noop("Turn the selection into a component with variants"),
    crate::i18n::tr_noop("Check the selection for spacing and contrast problems"),
];

/// The prompts offered on an empty conversation in Developer Mode, where the agent only reads.
const READ_SUGGESTIONS: &[&str] = &[
    crate::i18n::tr_noop("Give me the React code for the selection"),
    crate::i18n::tr_noop("What changed since the last saved version?"),
    crate::i18n::tr_noop("Which icons and images in the selection can I export?"),
    crate::i18n::tr_noop("Explain the spacing, colours and type of the selection"),
];

/// The chat panel's state, kept on the window.
#[derive(Default)]
pub struct Chat {
    /// `agents.json`'s contents and where it lives.
    pub agents: AgentsFile,
    path: Option<PathBuf>,
    loaded: bool,
    /// The Connections screen is showing instead of the conversation.
    pub settings_open: bool,
    pub error: Option<String>,
    pub draft: String,
    pub entries: Vec<Entry>,
    pub running: bool,
    pub auto: bool,
    pub usage: Usage,
    /// The undo depth the turn started at.
    turn_mark: Option<usize>,
    /// The document as the turn found it, and as the last finished step left it: comparing
    /// them with the document now tells which layers an answer, or a step, changed.
    turn_doc: Option<Arc<figcraft_doc::Document>>,
    step_doc: Option<Arc<figcraft_doc::Document>>,
    /// The tool card that just finished, waiting for its changed layers.
    last_ended: Option<usize>,
    /// The document on screen and its undo and redo depth, read each frame for the answers'
    /// Undo and Redo buttons.
    history_now: Option<(u64, (usize, usize))>,
    /// The turn's document as it is now, read with `history_now`.
    doc_now: Option<Arc<figcraft_doc::Document>>,
    /// The answer entry whose Undo or Redo ran last (or that just finished), and the document it
    /// left: its buttons work only while the document is still that one. The undo depth alone
    /// can come back to the same number after the person undid a step and made one of their own.
    answer_doc: Option<(usize, Arc<figcraft_doc::Document>)>,
    /// When the turn started and the tokens used before it, for the line under the answer.
    pub(crate) turn_started: Option<std::time::Instant>,
    usage_before: Usage,
    /// Layers named with @ in the composer, going with the next request beside the selection.
    pub(crate) mentioned: Vec<(LayerRef, icons::Icon)>,
    /// The @ being typed (its character index in the draft, and what follows it), the layers it
    /// matches, and the one the arrow keys are on.
    mention: Option<(usize, String)>,
    pub(crate) mention_hits: Vec<MentionHit>,
    mention_pick: usize,
    /// An @ the person closed with Escape: not offered again until they type another.
    mention_closed: Option<usize>,
    /// What kind of layers are selected, for the suggestions above the composer.
    sel_kind: SelKind,
    /// The tone dial's position for rewriting selected text: formal (-1) to casual (1), and
    /// concise (-1) to expanded (1).
    pub(crate) tone: [f64; 2],
    /// The design system summary last sent in this conversation (its hash): sent again only
    /// when it changed.
    design_sent: Option<u64>,
    /// Instructions for the model that go with the next request without showing in its bubble.
    hidden: Option<String>,
    /// The next request edits the selection in place: it goes as one version.
    one_version: bool,
    /// The skills: built in and the person's own (`agent-skills/` beside `agents.json`).
    pub(crate) skills: Vec<figcraft_agent::skills::Skill>,
    skills_dir: Option<PathBuf>,
    /// The Skills screen is showing, and the skill being edited there.
    pub skills_open: bool,
    skill_edit: Option<SkillDraft>,
    /// Skills attached to the next request with `/`, by name.
    pub(crate) picked_skills: Vec<String>,
    /// The `/` being typed and the skills it matches (indices into `skills`).
    slash: Option<(usize, String)>,
    slash_hits: Vec<usize>,
    /// The skill list last told to this conversation (its hash).
    catalog_sent: Option<u64>,

    /// The page list last told to this conversation (its hash).
    pages_sent: Option<u64>,

    /// The composer's id, to move its cursor after an @ is picked.
    composer_id: Option<egui::Id>,
    /// The window and document the conversation works in, pinned when a request is sent: a turn
    /// must not follow the person to another tab or window halfway through.
    pub(crate) window: Option<u64>,
    pub(crate) document: Option<u64>,
    /// The conversation on screen belongs to this file (a slug of its path or name).
    pub(crate) doc_key: Option<String>,
    /// Where the per-document chats are kept (`agent-chats/` beside `agents.json`).
    pub(crate) chats_dir: Option<PathBuf>,
    worker: Option<Worker>,
    pub(crate) bridge: Option<Bridge>,
    /// Calls waiting for their answer, to hand it back to the agent thread.
    pending: Vec<ReplyForward>,
    approvals: Vec<Approval>,
    /// Model lists being fetched, and the provider they belong to.
    fetching: Option<ModelFetch>,
    /// The API-key card that is open, and what is typed in it.
    key_card: Option<usize>,
    key_draft: String,
    trial: Option<KeyTrial>,
    /// The installed command-line agents, and a check on its way.
    cli: Vec<(ApiKind, CliStatus)>,
    cli_check: Option<CliCheck>,
    /// The Advanced settings of the active connection are open.
    advanced: bool,
    /// Give the composer the keyboard on the next frame (the tab was just opened).
    focus_composer: bool,
    /// Whether the composer had the keyboard on the last frame (a paste there may be an image).
    composer_focused: bool,
    /// The canvas selection as the composer's chips, with each layer's icon.
    selection: Vec<(LayerRef, icons::Icon)>,
    /// Selected layers the person took off the next request; forgotten when the selection changes.
    excluded: Vec<u64>,
    /// Images going with the next request.
    pub images: Vec<Attachment>,
    /// A rename from content waiting for the model's names ([`crate::rename_layers`]).
    pub(crate) rename_job: Option<crate::rename_layers::Job>,
    /// A vector generated from a description, waiting for the model's drawing
    /// ([`crate::generate_vector`]).
    pub(crate) vector_job: Option<crate::generate_vector::Job>,
    /// Requests typed while the agent was working, sent in turn when it finishes, each with
    /// whether it was typed in Developer Mode (it then reads only, whatever the mode when it goes).
    pub queue: Vec<(String, bool)>,
    /// Queued requests of other conversations (by conversation key), kept until that conversation
    /// is on screen again, with whether its last turn failed.
    parked: std::collections::HashMap<String, (Vec<(String, bool)>, bool)>,
    /// The last turn ended in an error: queued requests wait for the person.
    pub(crate) turn_failed: bool,
    /// The message an offered export last showed in [`Self::error`] ([`export_notice`]).
    export_notice: Option<String>,
    /// The request being sent was typed or first sent in Developer Mode: it came off the queue
    /// ([`Self::queue`]) or is tried again ([`retry`]).
    resend_read_only: bool,
    /// New chat was asked for while a turn was running: it opens once that turn is over.
    pending_new_chat: bool,
    /// The last request sent, for Try again.
    last_sent: Option<SentRequest>,
    /// Try again: the request `send` repeats instead of reading the composer.
    retry: Option<SentRequest>,
    /// Undo steps the agent's own calls added this turn (minus the ones they undid); anything
    /// else that changed the undo history was the person's.
    agent_steps: i64,
    /// The document as the agent's last call left it. Another one in its place means the person
    /// changed it in between, even where the undo depth came out the same (undo, then a new edit).
    agent_doc: Option<Arc<figcraft_doc::Document>>,
    /// The person changed the document between the agent's calls this turn.
    mixed: bool,
    /// The conversation on screen, when it is not the document's first one (`<slug>-<time>`).
    conv_key: Option<String>,
    /// Incremented whenever the active conversation is replaced or cleared, so per-row UI state
    /// (collapsed tool groups and raw Details disclosures) cannot bleed across conversations.
    conv_generation: u64,
    /// The document's conversations, listed when the history menu opens.
    pub(crate) past: Vec<PastChat>,
    /// The window drawing the panel is in Developer Mode: the agent reads the design and never
    /// changes it.
    pub(crate) read_only: bool,
    /// The running turn was sent in Developer Mode: its calls stay read-only to its end, whatever
    /// the window does meanwhile.
    pub(crate) turn_read_only: bool,
    /// The window the turn works in is in Developer Mode now (the agent's live flag).
    pub(crate) live_read_only: bool,
}

impl Chat {
    /// Read `agents.json` once, from the app's settings folder.
    pub fn ensure_loaded(&mut self, path: Option<PathBuf>) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let (mut file, error) = AgentsFile::load(path.as_deref());
        // A connection left without a key or a model (an earlier, half-finished setup) is
        // nothing to keep: the cards connect in one step now.
        let before = file.providers.len();
        file.providers.retain(|p| p.kind.is_cli() || p.ready() || !p.api_key.trim().is_empty() || !p.base_url.starts_with("https://"));
        if file.providers.len() != before {
            file.active = 0;
        }
        self.agents = file;
        self.auto = self.agents.permission == figcraft_agent::Permission::Auto;
        self.chats_dir = path.as_deref().and_then(Path::parent).map(|d| d.join("agent-chats"));
        self.skills_dir = path.as_deref().and_then(Path::parent).map(|d| d.join("agent-skills"));
        self.reload_skills();
        self.path = path;
        if let Some(e) = error {
            self.error = Some(e);
        }
    }

    /// Read the skills again (built in and the person's own) and hand them to the agent.
    pub(crate) fn reload_skills(&mut self) {
        self.skills = figcraft_agent::skills::load(self.skills_dir.as_deref());
        self.share_skills();
    }

    fn share_skills(&self) {
        if let Some(w) = &self.worker
            && let Ok(mut book) = w.skills.write()
        {
            book.clone_from(&self.skills);
        }
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    pub fn save(&mut self) {
        if let Err(e) = self.agents.save(self.path.as_deref()) {
            self.error = Some(e);
        }
    }

    /// Keep whether the window opens on the Agent tab; opening it gives the composer the keyboard.
    pub fn remember_tab(&mut self, agent: bool) {
        if agent {
            self.focus_composer = true;
        }
        if self.agents.panel != agent {
            self.agents.panel = agent;
            if self.path.is_some() {
                self.save();
            }
        }
    }

    /// Is there a provider with a model to send to?
    pub fn ready(&self) -> bool {
        self.agents.active().is_some_and(Provider::ready)
    }

    fn note(&mut self, text: impl Into<String>) {
        self.entries.push(Entry::Note(text.into()));
    }

    /// Apply one event from the worker.
    pub fn apply(&mut self, event: ChatEvent) {
        match event {
            ChatEvent::Text(t) => {
                if let Some(Entry::Assistant(text)) = self.entries.last_mut() {
                    text.push_str(&t);
                } else {
                    self.entries.push(Entry::Assistant(t));
                }
            }
            ChatEvent::ToolStart { name, args, .. } => {
                let title = if name == "run_command" || name == figcraft_agent::readonly::READ_TOOL {
                    args.get("command").and_then(Value::as_str).unwrap_or(name.as_str()).to_string()
                } else {
                    name.clone()
                };
                let step_title = Some(figcraft_agent::step_title(&name, Some(&args)));
                // An empty answer placeholder before the first tool is not a message.
                if matches!(self.entries.last(), Some(Entry::Assistant(t)) if t.trim().is_empty()) {
                    self.entries.pop();
                }
                self.entries.push(Entry::Tool {
                    title,
                    step_title,
                    label: String::new(),
                    summary: String::new(),
                    step_summary: None,
                    raw: String::new(),
                    state: ToolState::Running,
                    layers: Vec::new(),
                });
            }
            ChatEvent::ToolEnd { ok, name, title, text, summary, .. } => {
                let is_canonical_id = |s: &str| !s.is_empty() && !s.chars().any(char::is_whitespace);
                let state = if ok { ToolState::Ok } else { ToolState::Failed };
                let running = self.entries.iter().rposition(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
                let canonical = match running.and_then(|i| self.entries.get(i)) {
                    Some(Entry::Tool { title: existing, .. })
                        if is_canonical_id(existing) && *existing != "run_command" && *existing != figcraft_agent::readonly::READ_TOOL =>
                    {
                        existing.clone()
                    }
                    _ if is_canonical_id(&title) => title.clone(),
                    _ if is_canonical_id(&name) => name.clone(),
                    _ => title.clone(),
                };
                let parsed = summary.unwrap_or_else(|| figcraft_agent::step_summary(&canonical, &text, ok));
                let summary_fallback = parsed.to_english();
                let raw_text = figcraft_agent::format_raw_details(&canonical, &text, figcraft_agent::RAW_DETAILS_MAX_BYTES);
                if let Some(i) = running
                    && let Some(Entry::Tool { state: s, summary, step_summary, raw, title: t, step_title, label, .. }) = self.entries.get_mut(i)
                {
                    *s = state;
                    *summary = summary_fallback;
                    *step_summary = Some(parsed.clone());
                    *raw = raw_text;
                    *t = canonical;
                    if !title.is_empty() {
                        let end_title = figcraft_agent::step_title(&title, None);
                        let should_update = match (step_title.as_ref(), &end_title) {
                            (None, _) => true,
                            (Some(StepTitle::Raw(_)), _) => !matches!(end_title, StepTitle::Raw(_)),
                            (Some(StepTitle::LoadedSkill), StepTitle::LoadedSkillNamed(_)) => true,
                            (Some(StepTitle::DesignSystemRead), StepTitle::DesignSystemCreate | StepTitle::DesignSystemSkip) => true,
                            (Some(StepTitle::TookScreenshot), StepTitle::CheckingResult) => true,
                            _ => false,
                        };
                        if should_update {
                            *step_title = Some(end_title);
                            label.clear();
                        }
                    }
                    if ok && let Some(st) = step_title.take() {
                        *step_title = Some(st.for_outcome(&parsed));
                    }
                    self.last_ended = Some(i);
                } else {
                    let title_source = if title.is_empty() { canonical.as_str() } else { title.as_str() };
                    let base_title = figcraft_agent::step_title(title_source, None);
                    let step_title = Some(if ok { base_title.for_outcome(&parsed) } else { base_title });
                    self.entries.push(Entry::Tool {
                        title: canonical,
                        step_title,
                        label: String::new(),
                        summary: summary_fallback,
                        step_summary: Some(parsed),
                        raw: raw_text,
                        state,
                        layers: Vec::new(),
                    });
                    self.last_ended = Some(self.entries.len() - 1);
                }
            }
            ChatEvent::Permission { id, name, args, reason, reply } => {
                self.approvals.push(Approval { id, reason, name, args, reply });
            }
            ChatEvent::PermissionExpired { id } => self.approvals.retain(|a| a.id != id),
            ChatEvent::ExportOffer(offer) => {
                let roots = offer_ids(offer.roots);
                self.entries.push(Entry::Exports { assets: offer.assets, document: self.document, jobs: None, roots });
            }
            ChatEvent::Code { language, code } => self.entries.push(Entry::Code { language, code }),
            ChatEvent::Usage(u) => self.usage = u,
            ChatEvent::Error(e) => {
                self.drop_empty_answer();
                self.entries.push(Entry::Error(e));
                self.running = false;
                self.turn_failed = true;
            }
            ChatEvent::Done { stopped } => {
                self.running = false;
                self.drop_empty_answer();
                // A tool still marked running when the turn ended did not finish.
                for e in &mut self.entries {
                    if let Entry::Tool { state: s @ ToolState::Running, .. } = e {
                        *s = ToolState::Failed;
                    }
                }
                if stopped {
                    self.note(tr("Stopped."));
                }
            }
        }
    }

    /// The ids of the calls waiting for an Allow, oldest first.
    #[cfg(test)]
    pub(crate) fn approval_ids(&self) -> Vec<&str> {
        self.approvals.iter().map(|a| a.id.as_str()).collect()
    }

    /// A turn started now, with `before` used up to then.
    #[cfg(test)]
    pub(crate) fn started_turn(&mut self, before: Usage) {
        self.turn_started = Some(std::time::Instant::now());
        self.usage_before = before;
    }

    fn drop_empty_answer(&mut self) {
        if matches!(self.entries.last(), Some(Entry::Assistant(t)) if t.trim().is_empty()) {
            self.entries.pop();
        }
    }

    /// Start the agent thread if the panel has none (or the provider changed).
    pub fn start_worker(&mut self, ctx: &egui::Context) -> bool {
        let Some(provider) = self.agents.active().cloned() else {
            self.error = Some(tr("Connect a model first.").to_string());
            self.settings_open = true;
            return false;
        };
        if !provider.ready() {
            self.error = Some(tr("Choose a model first.").to_string());
            self.settings_open = true;
            return false;
        }
        // The window is idle between frames: every streamed delta and every tool answer wakes it.
        let wake: Arc<dyn Fn() + Send + Sync> = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let (bridge, remote) = bridge::pair(AGENT_NAME, wake.clone());
        self.bridge = Some(bridge);
        let worker = Worker::spawn(provider, remote, wake);
        worker.set_auto(self.auto);
        worker.set_review(self.agents.review);
        worker.set_read_only(self.live_read_only);
        if let Some(path) = self.context_path() {
            let _ = worker.set_history(Some(path));
        }
        self.worker = Some(worker);
        self.share_skills();
        true
    }

    fn clear_conversation(&mut self) {
        self.conv_generation = self.conv_generation.wrapping_add(1);
        self.entries.clear();
        self.approvals.clear();
        self.reset_turn();
        self.design_sent = None;
        self.catalog_sent = None;
        self.pages_sent = None;
        self.mentioned.clear();
        self.window = None;
        self.document = None;
        self.usage = Usage::default();
        if let Some(w) = &self.worker {
            let _ = w.clear();
        }
    }

    fn set_auto(&mut self, auto: bool) {
        self.auto = auto;
        self.agents.permission = if auto { figcraft_agent::Permission::Auto } else { figcraft_agent::Permission::AskFiles };
        self.save();
        if let Some(w) = &self.worker {
            w.set_auto(auto);
        }
    }

    /// The window drawing the panel is in Developer Mode or not: the panel offers reading and the
    /// next turn sent from it reads only, or gets its full tool set back. The agent's own live flag
    /// follows the window its turn works in instead ([`Self::take_bridge_calls`]).
    pub(crate) fn set_read_only(&mut self, on: bool) {
        self.read_only = on;
    }

    /// The window the turn works in (the one it was sent from), if a turn was sent.
    pub(crate) fn turn_window(&self) -> Option<u64> {
        self.window
    }

    /// Stop the turn and deny anything waiting for the person's Allow, so the agent is not left
    /// waiting for an answer that will not come.
    fn stop_all(&mut self) {
        if let Some(w) = &self.worker {
            w.stop();
        }
        for a in self.approvals.drain(..) {
            let _ = a.reply.send(false);
        }
    }

    /// Tokens used, and what they cost when the provider's prices are filled in.
    pub(crate) fn usage_line(&self) -> String {
        let u = self.usage;
        let mut line = trf("{input} in · {output} out", &[("input", &u.input), ("output", &u.output)]);
        if let Some(p) = self.agents.active() {
            let cost = (u.input as f64 * p.price_in + u.output as f64 * p.price_out) / 1_000_000.0;
            if cost > 0.0 {
                line.push_str(" · ");
                line.push_str(&trf("≈ ${cost} at API rates", &[("cost", &format!("{cost:.4}"))]));
            }
        }
        line
    }

    /// Forward the answers the UI thread gave the agent's tool calls.
    pub(crate) fn pump(&mut self) {
        let mut i = 0;
        while i < self.pending.len() {
            // A request of a call that is no longer wanted runs nothing unless the window started it.
            let (_, _, wanted, gate) = &self.pending[i];
            if wanted.as_ref().is_some_and(|w| !w()) && gate.cancel_if_open() == RequestState::Cancelled {
                let (_, out, _, _) = self.pending.remove(i);
                let _ = out.send(Err(figcraft_agent::bridge::NOT_WANTED.into()));
                continue;
            }
            match self.pending[i].0.try_recv() {
                Ok(reply) => {
                    let (_, out, _, _) = self.pending.remove(i);
                    let _ = out.send(reply.result);
                }
                Err(TryRecvError::Empty) => i += 1,
                Err(TryRecvError::Disconnected) => {
                    self.pending.remove(i);
                }
            }
        }
    }

    /// The tool calls waiting to run: each becomes a control request, exactly like one from the
    /// control channel, so window routing and screenshots apply, confined to what `roots` makes
    /// (asked once, when the first call arrives). Each carries
    /// [`READ_ONLY_MARK`] (the turn was sent in Developer Mode), which the window it reaches checks
    /// with its own mode just before it runs the call ([`refuse_in_developer_mode`]).
    ///
    /// `developer_mode`: the window the turn works in ([`Self::turn_window`]) is in Developer Mode
    /// now. It runs every frame, the Agent tab shown or not, so it keeps the agent's live flag
    /// current, and while that window is in Developer Mode, or the turn was sent in it, a call that
    /// isn't a read is refused here instead of run.
    pub(crate) fn take_bridge_calls(
        &mut self,
        roots: impl FnOnce() -> Option<Arc<figcraft_engine::file_access::Roots>>,
        developer_mode: bool,
    ) -> Vec<ControlRequest> {
        self.live_read_only = developer_mode;
        if let Some(w) = &self.worker {
            w.set_read_only(developer_mode);
        }
        let reading = developer_mode || (self.running && self.turn_read_only);
        let mut requests = Vec::new();
        // What Stop or a turn's end took back since the last frame runs nothing.
        self.pump();
        let Some(bridge) = &self.bridge else { return requests };
        let mut roots = Some(roots);
        let mut confined = None;
        while let Ok(call) = bridge.calls.try_recv() {
            if call.wanted.as_ref().is_some_and(|w| !w()) {
                let _ = call.reply.send(Err(figcraft_agent::bridge::NOT_WANTED.into()));
                continue;
            }
            if reading && !figcraft_agent::readonly::dispatch_allows(&call.method, &call.params) {
                let _ = call.reply.send(Err("Developer Mode only inspects: switch to Design (Shift+D) to edit".into()));
                continue;
            }
            let (tx, rx) = channel();
            // The window checks it again as it starts the request, whatever order its queue runs in.
            let state = RequestGate::while_wanted(call.wanted.clone());
            self.pending.push((rx, call.reply, call.wanted, state.clone()));
            let mut params = call.params;
            // The window the call reaches checks this, with its own mode, as it runs it.
            params[READ_ONLY_MARK] = json!(self.running && self.turn_read_only);
            if let Some(window) = self.window {
                params["window"] = json!(window);
            }
            // A window capture names it too: admission refuses one showing another file by then.
            if let Some(document) = self.document
                && matches!(call.method.as_str(), "engine.execute" | "document.inspect" | "node.get" | "ui.render" | "ui.screenshot")
            {
                params["document"] = json!(document);
            }
            if let Some(make) = roots.take() {
                confined = make();
            }
            requests.push(ControlRequest { id: json!(0), method: call.method, params, reply: tx, state, roots: confined.clone() });
        }
        requests
    }

    /// The file the model's conversation is kept in for the document on screen.
    fn context_path(&self) -> Option<PathBuf> {
        let (dir, key) = (self.chats_dir.as_ref()?, self.conv()?);
        Some(dir.join(format!("{key}.context.json")))
    }

    /// The conversation on screen: the document's own key, or the newer one it moved to.
    fn conv(&self) -> Option<String> {
        self.conv_key.clone().or_else(|| self.doc_key.clone())
    }

    /// The file naming which conversation is current for the document.
    fn current_path(&self) -> Option<PathBuf> {
        Some(self.chats_dir.as_ref()?.join(format!("{}.current", self.doc_key.as_ref()?)))
    }

    /// Show conversation `key` of this document (a new one when it has no files yet).
    pub(crate) fn switch_conversation(&mut self, key: String) {
        self.save_entries();
        self.park_queue();
        self.conv_generation = self.conv_generation.wrapping_add(1);
        self.conv_key = (Some(&key) != self.doc_key.as_ref()).then_some(key.clone());
        if let Some(path) = self.current_path() {
            let _ = figcraft_agent::config::write_private(&path, key.as_bytes());
        }
        self.entries = self.load_entries();
        self.approvals.clear();
        self.unpark_queue();
        self.reset_turn();
        self.design_sent = None;
        self.catalog_sent = None;
        self.pages_sent = None;
        self.mentioned.clear();
        self.usage = Usage::default();
        if let Some(w) = &self.worker {
            let _ = w.set_history(self.context_path());
        }
    }

    /// Start an empty conversation, keeping the current one in the history.
    pub(crate) fn new_conversation(&mut self) {
        let Some(doc) = self.doc_key.clone() else {
            self.clear_conversation();
            return;
        };
        if self.entries.is_empty() {
            return;
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        self.switch_conversation(format!("{doc}-{stamp}"));
    }

    /// This document's conversations, newest first.
    pub(crate) fn list_conversations(&mut self) {
        self.past.clear();
        let (Some(dir), Some(doc)) = (self.chats_dir.clone(), self.doc_key.clone()) else { return };
        let Ok(read) = std::fs::read_dir(&dir) else { return };
        let current = self.conv();
        let mut found: Vec<(std::time::SystemTime, PastChat)> = Vec::new();
        for e in read.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(key) = name.strip_suffix(".ui.json") else { continue };
            let ours = key == doc || key.strip_prefix(&doc).and_then(|r| r.strip_prefix('-')).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()));
            if !ours {
                continue;
            }
            let entries =
                std::fs::read(e.path()).ok().and_then(|b| serde_json::from_slice::<EntriesFile>(&b).ok()).map(|f| f.entries).unwrap_or_default();
            let Some(first) = entries.iter().find_map(|e| if let Entry::User(t) = e { Some(t.clone()) } else { None }) else { continue };
            let when = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            let title: String = first.lines().next().unwrap_or("").chars().take(60).collect();
            found.push((when, PastChat { key: key.to_string(), title, current: current.as_deref() == Some(key) }));
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        self.past = found.into_iter().map(|(_, p)| p).collect();
    }

    /// Forget conversation `key` of this document.
    fn delete_conversation(&mut self, key: &str) {
        if let Some(dir) = &self.chats_dir {
            for ext in ["ui.json", "context.json"] {
                let _ = std::fs::remove_file(dir.join(format!("{key}.{ext}")));
            }
        }
        if self.conv().as_deref() == Some(key) {
            self.entries.clear();
            if let Some(doc) = self.doc_key.clone() {
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                self.switch_conversation(format!("{doc}-{stamp}"));
            }
        }
        self.parked.remove(key);
        self.past.retain(|p| p.key != key);
    }

    /// The file the panel's conversation is kept in for the document on screen.
    fn entries_path(&self, key: &str) -> Option<PathBuf> {
        let dir = self.chats_dir.as_ref()?;
        Some(dir.join(format!("{key}.ui.json")))
    }

    /// Show the conversation of the document now in front (a tab switch, a new file). A running
    /// turn keeps the conversation it started with.
    fn sync_document(&mut self, key: Option<String>) {
        if self.running || self.doc_key == key {
            return;
        }
        self.save_entries();
        self.park_queue();
        self.conv_generation = self.conv_generation.wrapping_add(1);
        self.doc_key = key;
        // The document may have moved on to a newer conversation.
        self.conv_key = self
            .current_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && Some(k) != self.doc_key.as_ref() && !k.contains(['/', '\\', '.']));
        self.entries = self.load_entries();
        self.unpark_queue();
        self.approvals.clear();
        self.reset_turn();
        self.design_sent = None;
        self.catalog_sent = None;
        self.pages_sent = None;
        self.mentioned.clear();
        if let Some(w) = &self.worker {
            let _ = w.set_history(self.context_path());
        }
    }

    /// Requests queued in the conversation on screen wait for it, not for the next one shown.
    fn park_queue(&mut self) {
        if let Some(conv) = self.conv()
            && !self.queue.is_empty()
        {
            self.parked.insert(conv, (std::mem::take(&mut self.queue), self.turn_failed));
        }
        self.queue.clear();
    }

    /// The requests that waited for the conversation now on screen.
    fn unpark_queue(&mut self) {
        (self.queue, self.turn_failed) = self.conv().and_then(|c| self.parked.remove(&c)).unwrap_or_default();
    }

    /// Keep the conversation on disk (the last 200 lines), beside the agent's own context.
    pub fn save_entries(&self) {
        let Some(key) = self.conv() else { return };
        let Some(path) = self.entries_path(&key) else { return };
        let mut start = self.entries.len().saturating_sub(200);
        // A request kept keeps its Developer Mode mark (just before it), so its retry reads only.
        if start > 0 && matches!(self.entries[start - 1], Entry::ReadOnly) {
            start -= 1;
        }
        let file = EntriesFile { version: 1, entries: self.entries[start..].to_vec() };
        if let Ok(bytes) = serde_json::to_vec(&file) {
            let _ = figcraft_agent::config::write_private(&path, &bytes);
        }
    }

    pub(crate) fn load_entries(&self) -> Vec<Entry> {
        let Some(path) = self.conv().and_then(|k| self.entries_path(&k)) else { return Vec::new() };
        let Ok(bytes) = std::fs::read(&path) else { return Vec::new() };
        match serde_json::from_slice::<EntriesFile>(&bytes) {
            Ok(file) if file.version == 1 => file.entries,
            _ => Vec::new(),
        }
    }

    /// Once a turn is over, work out how many undo steps it added, for "Undo turn".
    pub fn finish_turn(&mut self, session: &figcraft_engine::Session) {
        self.history_now = session.ds().ok().map(|d| (d.uid, session.undo_depth()));
        self.doc_now = doc_of(session, self.document);
        if self.running {
            return;
        }
        if let Some(start) = self.turn_started.take()
            && !matches!(self.entries.last(), Some(Entry::Error(_)))
        {
            // A program's counts saturate rather than overflow: each count's change first, then their sum.
            let (now, before) = (self.usage, self.usage_before);
            let tokens = now.input.saturating_sub(before.input).saturating_add(now.output.saturating_sub(before.output));
            self.entries.push(Entry::Stats { secs: start.elapsed().as_secs(), tokens });
        }
        let Some(before) = self.turn_doc.take() else { return };
        let mark = self.turn_mark.take();
        self.step_doc = None;
        let Some(now) = doc_of(session, self.document) else { return };
        let layers = changed_layers(&before, &now);
        // Undo steps count only on the document the turn worked in, while it is in front.
        let (mut steps, depth) = match (mark, self.history_now) {
            (Some(mark), Some((uid, (depth, _)))) if Some(uid) == self.document => (depth.saturating_sub(mark), depth),
            _ => (0, 0),
        };
        // Undo answer takes back only the agent's steps: when the person also changed the
        // history during the turn, the steps are mixed, and it is not offered.
        let moved = depth as i64 - mark.unwrap_or(depth) as i64;
        self.check_agent_doc(session);
        if steps > 0 && (moved != self.agent_steps || self.mixed) {
            steps = 0;
            self.note(tr("You edited the file while the agent worked, so Undo answer is off for this turn; use Edit › Undo."));
        }
        if steps > 0 || !layers.is_empty() {
            self.answer_doc = Some((self.entries.len(), now));
            self.entries.push(Entry::Changes { layers, steps, depth, undone: false, live: true });
        }
    }

    /// A tool card just finished: note the layers its step changed.
    pub fn record_step(&mut self, session: &figcraft_engine::Session) {
        let Some(i) = self.last_ended.take() else { return };
        let Some(now) = doc_of(session, self.document) else { return };
        let before = self.step_doc.replace(now.clone()).or_else(|| self.turn_doc.clone());
        if let (Some(before), Some(Entry::Tool { layers, .. })) = (before, self.entries.get_mut(i)) {
            *layers = changed_layers(&before, &now);
        }
    }

    /// Put the layer offered at `i` for the @ being typed into the request: its name replaces
    /// what was typed after the @, and it joins the chips.
    pub(crate) fn pick_mention(&mut self, ctx: &egui::Context, i: usize) {
        let (Some((at, query)), Some(hit)) = (self.mention.take(), self.mention_hits.get(i).cloned()) else { return };
        let chars: Vec<char> = self.draft.chars().collect();
        let end = (at + 1 + query.chars().count()).min(chars.len());
        let inserted = format!("@{} ", hit.layer.name);
        let mut text: String = chars[..at].iter().collect();
        text.push_str(&inserted);
        text.extend(&chars[end..]);
        self.draft = text;
        let cursor = at + inserted.chars().count();
        if let Some(id) = self.composer_id
            && let Some(mut state) = egui::TextEdit::load_state(ctx, id)
        {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(cursor))));
            state.store(ctx, id);
        }
        if !self.mentioned.iter().any(|(l, _)| l.id == hit.layer.id) {
            self.mentioned.push((hit.layer, hit.icon));
        }
        self.mention_hits.clear();
        self.mention_pick = 0;
        self.focus_composer = true;
    }

    /// Attach the skill offered at `i` for the `/` being typed; what was typed after the / goes.
    pub(crate) fn pick_skill(&mut self, ctx: &egui::Context, i: usize) {
        let (Some((at, query)), Some(name)) = (self.slash.take(), self.slash_hits.get(i).and_then(|i| self.skills.get(*i)).map(|s| s.name.clone()))
        else {
            return;
        };
        let chars: Vec<char> = self.draft.chars().collect();
        let end = (at + 1 + query.chars().count()).min(chars.len());
        let mut text: String = chars[..at].iter().collect();
        text.extend(chars[end..].iter().skip_while(|c| **c == ' '));
        self.draft = text;
        if let Some(id) = self.composer_id
            && let Some(mut state) = egui::TextEdit::load_state(ctx, id)
        {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
            state.store(ctx, id);
        }
        if !self.picked_skills.contains(&name) {
            self.picked_skills.push(name);
        }
        self.slash_hits.clear();
        self.mention_pick = 0;
        self.focus_composer = true;
    }

    /// The Skills screen: the list, or the skill being edited.
    pub fn skills_ui(&mut self, ui: &mut Ui) -> Option<Action> {
        let mut action = None;
        self.header(ui, &mut action);
        let t = Tokens::get(ui.ctx());
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(12.0);
            if let Some(e) = &self.error {
                inset(ui, |ui| {
                    crate::controls::error_notice(ui, e.as_str());
                });
            }
            if self.skill_edit.is_some() {
                self.skill_editor(ui, &t);
                return;
            }
            heading(
                ui,
                &t,
                tr("Skills"),
                tr("Instructions the agent follows for a kind of work. Type / in the box to add one to a request; the agent also loads one when it fits."),
            );
            inset(ui, |ui| {
                if ui.action(tr("New skill")).clicked() {
                    self.skill_edit = Some(SkillDraft::default());
                }
            });
            ui.add_space(8.0);
            let mut open = None;
            for (i, sk) in self.skills.iter().enumerate() {
                inset(ui, |ui| {
                    let w = ui.available_width();
                    let desc = ui.painter().layout(sk.description.clone(), regular(10.5), t.text_secondary, w - 20.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, desc.size().y + 30.0), Sense::click());
                    let fill = if resp.hovered() { t.hover } else { t.panel };
                    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                    ui.painter().text(rect.min + vec2(10.0, 8.0), egui::Align2::LEFT_TOP, &sk.name, semibold(11.5), t.text);
                    if sk.builtin {
                        ui.painter().text(pos2(rect.max.x - 10.0, rect.min.y + 9.0), egui::Align2::RIGHT_TOP, tr("Built in"), regular(9.5), t.text_tertiary);
                    }
                    ui.painter().galley(rect.min + vec2(10.0, 24.0), desc, t.text_secondary);
                    let name = format!("{}: {}", sk.name, sk.description);
                    a11y::named_button(&resp, &name);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open = Some(i);
                    }
                });
                ui.add_space(6.0);
            }
            if let Some(sk) = open.and_then(|i| self.skills.get(i)) {
                self.skill_edit = Some(SkillDraft {
                    name: sk.name.clone(),
                    description: sk.description.clone(),
                    body: sk.body.clone(),
                    file: sk.file.clone(),
                    builtin: sk.builtin,
                });
            }
        });
        action
    }

    fn skill_editor(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(draft) = self.skill_edit.as_mut() else { return };
        let editable = !draft.builtin;
        let mut save = false;
        let mut delete = false;
        let mut copy = false;
        inset(ui, |ui| {
            if !editable {
                ui.caption(
                    RichText::new(tr("A built-in skill. Make a copy to change it; your copy replaces it."))
                        .font(regular(10.5))
                        .color(t.text_secondary),
                );
                ui.add_space(6.0);
            }
            ui.caption(RichText::new(tr("Name")).font(regular(10.5)).color(t.text_secondary));
            let r = ui
                .add_enabled_ui(editable, |ui| crate::controls::input(ui, crate::controls::field(&mut draft.name, tr("Name")), ui.available_width()))
                .inner;
            a11y::label(&r, tr("Name"));
            ui.add_space(6.0);
            ui.caption(RichText::new(tr("When to use it")).font(regular(10.5)).color(t.text_secondary));
            let r = ui
                .add_enabled_ui(editable, |ui| {
                    crate::controls::input(
                        ui,
                        crate::controls::field(&mut draft.description, tr("When to use it"))
                            .placeholder(tr("One line: the agent reads it to decide")),
                        ui.available_width(),
                    )
                })
                .inner;
            a11y::label(&r, tr("When to use it"));
            ui.add_space(6.0);
            ui.caption(RichText::new(tr("Instructions")).font(regular(10.5)).color(t.text_secondary));
            let r = ui.add_enabled(
                editable,
                egui::TextEdit::multiline(&mut draft.body).font(egui::FontId::monospace(10.5)).desired_rows(14).desired_width(f32::INFINITY),
            );
            a11y::label(&r, tr("Instructions"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if editable {
                    save = ui.add_enabled(!draft.name.trim().is_empty(), crate::controls::Action::new(tr("Save"))).clicked();
                    if draft.file.is_some() {
                        delete = ui.action(tr("Delete")).clicked();
                    }
                } else {
                    copy = ui.action(tr("Make a copy to edit")).clicked();
                }
            });
        });
        if copy {
            draft.builtin = false;
            draft.file = None;
            return;
        }
        let Some(dir) = self.skills_dir.clone() else {
            if save || delete {
                self.error = Some(tr("Skills can't be saved: the app has no settings folder.").to_string());
            }
            return;
        };
        if save {
            let draft = draft.clone();
            match figcraft_agent::skills::save(&dir, &draft.name, &draft.description, &draft.body, draft.file.as_deref()) {
                Ok(_) => {
                    self.skill_edit = None;
                    self.error = None;
                    self.reload_skills();
                    self.catalog_sent = None;
                }
                Err(e) => self.error = Some(e),
            }
        } else if delete {
            if let Some(file) = draft.file.clone()
                && let Err(e) = std::fs::remove_file(&file)
            {
                self.error = Some(trf("Can't delete {path}: {error}", &[("path", &file.display()), ("error", &e)]));
                return;
            }
            self.skill_edit = None;
            self.reload_skills();
            self.catalog_sent = None;
        }
    }

    /// A request goes out: pin the document in front, and note it as it is now, to tell later
    /// what the answer changed.
    pub(crate) fn begin_turn(&mut self, session: &figcraft_engine::Session) {
        self.reset_turn();
        self.running = true;
        self.document = session.ds().ok().map(|d| d.uid);
        self.turn_doc = session.ds().ok().map(|d| d.doc.clone());
        self.turn_mark = Some(session.undo_depth().0);
        self.agent_steps = 0;
        self.agent_doc = self.turn_doc.clone();
        self.mixed = false;
        self.turn_failed = false;
        self.turn_started = Some(std::time::Instant::now());
        self.usage_before = self.usage;
    }

    /// Note that the document changed since the agent last left it (the person's edit).
    fn check_agent_doc(&mut self, session: &figcraft_engine::Session) {
        if let (Some(left), Some(now)) = (&self.agent_doc, doc_of(session, self.document))
            && !Arc::ptr_eq(left, &now)
        {
            self.mixed = true;
        }
    }

    /// One of the agent's calls is about to run: its undo depth on the turn's document while that
    /// is in front, for [`after_agent_call`](Self::after_agent_call).
    pub(crate) fn before_agent_call(&mut self, session: &figcraft_engine::Session) -> Option<usize> {
        self.check_agent_doc(session);
        session.ds().ok().filter(|d| Some(d.uid) == self.document).map(|_| session.undo_depth().0)
    }

    /// The agent's call ran: count its undo steps and keep the document as it left it.
    pub(crate) fn after_agent_call(&mut self, session: &figcraft_engine::Session, before: usize) {
        if session.ds().ok().is_some_and(|d| Some(d.uid) == self.document) {
            self.agent_steps += session.undo_depth().0 as i64 - before as i64;
        }
        self.agent_doc = doc_of(session, self.document);
    }

    fn reset_turn(&mut self) {
        self.turn_mark = None;
        self.turn_doc = None;
        self.step_doc = None;
        self.last_ended = None;
        self.turn_started = None;
    }

    /// Whether the answer's changes at entry `i` can be undone now: the last answer with changes,
    /// made in this run, on the document in front, with nothing done since, outside Developer Mode.
    pub(crate) fn can_undo(&self, i: usize) -> bool {
        let last = self.entries.iter().rposition(|e| matches!(e, Entry::Changes { .. }));
        self.can_undo_with(i, last)
    }

    fn can_undo_with(&self, i: usize, last_changes: Option<usize>) -> bool {
        match self.entries.get(i) {
            Some(Entry::Changes { steps, depth, undone: false, live: true, .. }) => {
                !self.running
                    && !self.read_only
                    && last_changes == Some(i)
                    && *steps > 0
                    && self.left_by(i)
                    && self.history_now.is_some_and(|(uid, (d, _))| Some(uid) == self.document && d == *depth)
            }
            _ => false,
        }
    }

    /// Whether the document is still the one the answer at entry `i` (or its last Undo or Redo)
    /// left: nothing else changed it since.
    fn left_by(&self, i: usize) -> bool {
        matches!((&self.answer_doc, &self.doc_now), (Some((at, left)), Some(now)) if *at == i && Arc::ptr_eq(left, now))
    }

    /// Whether the undone changes at entry `i` can come back: nothing was done since the undo, and
    /// the window isn't in Developer Mode.
    pub(crate) fn can_redo(&self, i: usize) -> bool {
        match self.entries.get(i) {
            Some(Entry::Changes { steps, depth, undone: true, live: true, .. }) => {
                !self.running
                    && !self.read_only
                    && self.left_by(i)
                    && self.history_now.is_some_and(|(uid, (d, r))| Some(uid) == self.document && d + steps == *depth && r >= *steps)
            }
            _ => false,
        }
    }

    /// Attach an image (PNG, JPEG, WebP or GIF bytes) to the next request: scaled down to what
    /// vision models read, re-encoded as PNG, with a thumbnail for its chip.
    pub(crate) fn attach_png(&mut self, ctx: &egui::Context, name: String, bytes: &[u8]) {
        if self.images.len() >= MAX_IMAGES {
            self.error = Some(trf("At most {count} images go with one request.", &[("count", &MAX_IMAGES)]));
            return;
        }
        let decoded = match crate::menus::decode_pasted_image(bytes) {
            Ok(i) => i,
            Err(e) => {
                self.error = Some(trf("{name} is not an image this app reads: {error}", &[("name", &name), ("error", &e)]));
                return;
            }
        };
        let decoded = if decoded.width().max(decoded.height()) > IMAGE_SIDE {
            decoded.resize(IMAGE_SIDE, IMAGE_SIDE, image::imageops::FilterType::Triangle)
        } else {
            decoded
        };
        let mut png = Vec::new();
        if let Err(e) = decoded.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png) {
            self.error = Some(trf("Can't attach {name}: {error}", &[("name", &name), ("error", &e)]));
            return;
        }
        use base64::Engine as _;
        let data = base64::engine::general_purpose::STANDARD.encode(&png);
        let small = decoded.thumbnail(48, 48).to_rgba8();
        let thumb = ctx.load_texture(
            format!("agent-attachment-{}-{}", self.images.len(), data.len()),
            egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], small.as_raw()),
            egui::TextureOptions::LINEAR,
        );
        self.images.push(Attachment {
            name,
            source_bytes: bytes.len() as u64,
            image: figcraft_agent::neutral::Image { mime: "image/png".into(), data },
            thumb: Some(thumb),
        });
        self.error = None;
    }

    // ---- Connections ----------------------------------------------------------------------

    /// Tell the worker about the active provider (a new model, another connection).
    fn push_provider(&mut self) {
        self.save();
        if let Some(p) = self.agents.active().cloned()
            && let Some(w) = &self.worker
        {
            let _ = w.set_provider(p);
            w.set_review(self.agents.review);
        }
    }

    /// Add `provider`, replacing a connection of the same name, and make it the active one.
    pub(crate) fn connect(&mut self, provider: Provider) {
        let index = match self.agents.providers.iter().position(|p| p.name == provider.name && p.kind == provider.kind) {
            Some(i) => {
                self.agents.providers[i] = provider;
                i
            }
            None => {
                self.agents.providers.push(provider);
                self.agents.providers.len() - 1
            }
        };
        self.agents.active = index;
        self.error = None;
        self.push_provider();
    }

    /// Check which command-line agents are installed and signed in, off the UI thread.
    fn refresh_cli(&mut self, ctx: &egui::Context) {
        if self.cli_check.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let found: Vec<(ApiKind, CliStatus)> =
                SUBSCRIPTIONS.iter().filter_map(|s| Some((s.kind, craft_agent::status(s.kind.cli_kind()?)))).collect();
            let _ = tx.send(found);
            ctx.request_repaint();
        });
        self.cli_check = Some(rx);
    }

    fn cli_status(&self, kind: ApiKind) -> Option<&CliStatus> {
        self.cli.iter().find(|(k, _)| *k == kind).map(|(_, s)| s)
    }

    /// Try the key typed on preset `index`'s card: list the endpoint's models, then pick one.
    fn try_key(&mut self, index: usize, ctx: &egui::Context) {
        let Some(preset) = PRESETS.get(index) else { return };
        let key = self.key_draft.trim().to_string();
        if preset.needs_key() && key.is_empty() {
            self.error = Some(tr("Paste your API key first.").to_string());
            return;
        }
        let mut provider = Provider::from_preset(preset);
        provider.api_key = key;
        // A key already connected under this preset keeps its tuned settings.
        if let Some(old) = self.agents.providers.iter().find(|p| p.name == provider.name && p.kind == provider.kind) {
            provider.context_window = old.context_window;
            provider.max_tokens = old.max_tokens;
            provider.vision = old.vision;
            provider.reasoning = old.reasoning;
            provider.price_in = old.price_in;
            provider.price_out = old.price_out;
        }
        let prefer = preset.prefer;
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = figcraft_agent::list_model_catalog(&provider).map(|catalog| {
                provider.model = figcraft_agent::pick_model(prefer, &catalog.models).unwrap_or_default();
                provider.models = catalog.models;
                provider.model_efforts = catalog.efforts;
                provider
            });
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.error = None;
        self.trial = Some((index, rx));
    }

    /// Answers that arrived from background checks.
    fn poll(&mut self) {
        if let Some(rx) = &self.cli_check {
            match rx.try_recv() {
                Ok(found) => {
                    self.cli = found;
                    self.cli_check = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.cli_check = None,
            }
        }
        if let Some((index, rx)) = &self.trial {
            let index = *index;
            match rx.try_recv() {
                Ok(Ok(provider)) => {
                    self.trial = None;
                    self.key_card = None;
                    self.key_draft.clear();
                    let local = PRESETS.get(index).is_some_and(|p| !p.needs_key());
                    if provider.model.is_empty() {
                        self.error = Some(tr("Connected, but the provider listed no chat model. Pick one under Advanced.").to_string());
                    }
                    self.connect(provider);
                    if !local && self.error.is_none() {
                        self.settings_open = false;
                    }
                }
                Ok(Err(e)) => {
                    self.trial = None;
                    self.error = Some(friendly_error(&e));
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.trial = None,
            }
        }
        let Some((index, identity, rx)) = &self.fetching else { return };
        let index = *index;
        match rx.try_recv() {
            Ok(Ok(catalog)) => {
                // Only to the connection that asked: a row removed meanwhile moved the others.
                let mut updated = false;
                if let Some(p) = self.agents.providers.get_mut(index).filter(|p| fetch_identity(p) == *identity) {
                    p.models = catalog.models;
                    p.model_efforts = catalog.efforts;
                    updated = true;
                }
                self.fetching = None;
                if updated && index == self.agents.active {
                    self.push_provider();
                } else {
                    self.save();
                }
            }
            Ok(Err(e)) => {
                self.error = Some(e);
                self.fetching = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.fetching = None,
        }
    }

    pub(crate) fn fetch_models(&mut self, ctx: &egui::Context) {
        let Some(p) = self.agents.active().cloned() else { return };
        let index = self.agents.active;
        let identity = fetch_identity(&p);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(figcraft_agent::list_model_catalog(&p));
            ctx.request_repaint();
        });
        self.fetching = Some((index, identity, rx));
    }

    // ---- Drawing ----------------------------------------------------------------------------

    fn header(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = Tokens::get(ui.ctx());
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(PAD - 4.0, 0.0))).layout(Layout::left_to_right(Align::Center)));
        if self.skills_open {
            if icon_button(&mut row, icons::Icon::ChevronLeft, tr("Back")) {
                if self.skill_edit.is_some() {
                    self.skill_edit = None;
                } else {
                    self.skills_open = false;
                    self.focus_composer = true;
                }
            }
            row.label(RichText::new(tr("Skills")).font(semibold(13.0)).color(t.text));
        } else if self.settings_open {
            if icon_button(&mut row, icons::Icon::ChevronLeft, tr("Back")) {
                *action = Some(Action::CloseSettings);
            }
            row.label(RichText::new(tr("Connections")).font(semibold(13.0)).color(t.text));
        } else {
            row.add_space(4.0);
            row.label(RichText::new(tr("Agent")).font(semibold(13.0)).color(t.text));
            row.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icons::Icon::Dots, tr("Connections")) {
                    *action = Some(Action::OpenSettings);
                }
                if icon_button(ui, icons::Icon::Library, tr("Skills")) {
                    *action = Some(Action::OpenSkills);
                }
                let history = icon_response(ui, icons::Icon::Clock, tr("Chat history"));
                if history.clicked() {
                    self.list_conversations();
                }
                crate::right::menu_popup(&history).show(|ui| {
                    ui.set_min_width(220.0);
                    if self.past.is_empty() {
                        ui.caption(RichText::new(tr("No earlier chats for this file")).font(regular(10.5)).color(t.text_secondary));
                    }
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for p in &self.past {
                            ui.horizontal(|ui| {
                                let label = check_mark(p.current, &p.title);
                                if crate::right::menu_item(ui, &label, "") {
                                    *action = Some(Action::OpenChat(p.key.clone()));
                                    ui.close();
                                }
                            });
                        }
                    });
                    if self.past.iter().any(|p| p.current) {
                        ui.rule();
                        if crate::right::menu_item(ui, tr("Delete this chat"), "") {
                            if let Some(p) = self.past.iter().find(|p| p.current) {
                                *action = Some(Action::DeleteChat(p.key.clone()));
                            }
                            ui.close();
                        }
                    }
                });
                if !self.entries.is_empty() && icon_button(ui, icons::Icon::Plus, tr("New chat")) {
                    *action = Some(Action::NewChat);
                }
            });
        }
        ui.painter().line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, t.border));
    }

    /// The conversation tab: the messages above, the composer pinned below.
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Action> {
        self.poll();
        let mut action = None;
        self.header(ui, &mut action);
        let t = Tokens::get(ui.ctx());

        egui::Panel::bottom("agent_composer").resizable(false).frame(egui::Frame::NONE).show(ui, |ui| {
            self.composer(ui, &t, &mut action);
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            if self.entries.is_empty() && !self.running && self.approvals.is_empty() {
                if self.ready() {
                    self.suggestions(ui, &t, &mut action);
                } else {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.add_space(12.0);
                        heading(ui, &t, tr("Connect a model"), tr("Choose how the agent reaches an AI model. It takes one step."));
                        self.connections_body(ui, &t, &mut action, false);
                    });
                }
                return;
            }
            egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(10.0);
                self.messages(ui, &t, &mut action);
                ui.add_space(10.0);
            });
        });
        action
    }

    fn suggestions(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(20.0);
            if self.read_only {
                heading(ui, t, tr("What do you want to know?"), tr("Ask about the selection, its code or what changed."));
            } else {
                heading(
                    ui,
                    t,
                    tr("What should we design?"),
                    tr("The agent works on this canvas: describe a screen, or select layers and ask for a change."),
                );
            }
            ui.add_space(6.0);
            // In design mode the last one draws an editable icon (`vector.generate`) rather than asking the agent;
            // Developer Mode leaves it out because it edits the file.
            let (list, vector) = if self.read_only { (READ_SUGGESTIONS, None) } else { (SUGGESTIONS, Some(VECTOR_SUGGESTION)) };
            for (s, vector) in list.iter().map(|s| (*s, false)).chain(vector.map(|v| (v, true))) {
                let label = tr(s);
                inset(ui, |ui| {
                    let w = ui.available_width();
                    let galley = ui.painter().layout(label.to_string(), regular(11.5), t.text, w - 20.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, galley.size().y + 16.0), Sense::click());
                    let fill = if resp.hovered() { t.hover } else { t.panel };
                    ui.painter().rect(rect, CornerRadius::same(8), fill, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                    ui.painter().galley(pos2(rect.min.x + 10.0, rect.min.y + 8.0), galley, t.text);
                    a11y::named_button(&resp, label);
                    if resp.clicked() {
                        *action = Some(if vector { Action::GenerateVector(label.to_string()) } else { Action::SendText(label.to_string()) });
                    }
                });
                ui.add_space(6.0);
            }
        });
    }

    fn messages(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        let last_user = self.entries.iter().rposition(|e| matches!(e, Entry::User(_)));
        let last_changes = self.entries.iter().rposition(|e| matches!(e, Entry::Changes { .. }));
        let clip = ui.clip_rect();
        let width = ui.available_width();
        let item_spacing_y = ui.spacing().item_spacing.y;
        let width_bits = width.to_bits();
        let ppp_bits = ui.ctx().pixels_per_point().to_bits();
        let font_rev = ui.ctx().fonts_mut(|f| f.cache_revision_and_mark_used());
        let tools_scope = ui.scope_id();
        let cache_id = tools_scope.with("chat_entry_heights");
        let md_cache_id = tools_scope.with("chat_markdown_cache");
        let focus_id = tools_scope.with("chat_focus");
        let disclosures_id = tools_scope.with("chat_disclosures");
        let gen_id = tools_scope.with("chat_conv_generation");
        let switched = ui.data(|d| d.get_temp::<u64>(gen_id)).is_some_and(|g| g != self.conv_generation);
        ui.data_mut(|d| d.insert_temp(gen_id, self.conv_generation));
        if switched {
            ui.data_mut(|d| {
                d.remove_temp::<ChatHeightCache>(cache_id);
                d.remove_temp::<ChatMarkdownCache>(md_cache_id);
                d.remove_temp::<ChatDisclosures>(disclosures_id);
            });
            crate::controls::VirtualFocusPass::reset(ui, focus_id);
        }
        let mut disclosures = ui.data_mut(|d| d.remove_temp::<ChatDisclosures>(disclosures_id)).unwrap_or_default();
        let mut cache = ui
            .data_mut(|d| d.remove_temp::<ChatHeightCache>(cache_id))
            .filter(|c| c.width_bits == width_bits && c.ppp_bits == ppp_bits && c.font_rev.as_ref() == Some(&font_rev))
            .unwrap_or_else(|| ChatHeightCache { width_bits, ppp_bits, font_rev: Some(font_rev), heights: std::collections::HashMap::new() });
        let mut md_cache = ui.data_mut(|d| d.remove_temp::<ChatMarkdownCache>(md_cache_id)).unwrap_or_default();
        let accessible = crate::a11y::active(ui.ctx());
        let screen_reader = ui.memory(|m| m.options.screen_reader);
        let mut blocks: Vec<(usize, usize, bool, bool)> = Vec::new();
        let mut seen_user = false;
        let mut i = 0;
        while i < self.entries.len() {
            let next_i = if matches!(self.entries[i], Entry::Tool { .. }) {
                self.entries[i..].iter().position(|e| !matches!(e, Entry::Tool { .. })).map_or(self.entries.len(), |n| i + n)
            } else {
                i + 1
            };
            let has_user_before = seen_user;
            if matches!(&self.entries[i], Entry::User(_)) {
                seen_user = true;
            }
            if matches!(&self.entries[i], Entry::ReadOnly) || matches!(&self.entries[i], Entry::Assistant(text) if text.trim().is_empty()) {
                cache.heights.remove(&i);
                md_cache.parsed.remove(&i);
                i = next_i;
                continue;
            }
            let focusable = screen_reader || self.entry_has_focusable(i, next_i, last_user, last_changes);
            blocks.push((i, next_i, focusable, has_user_before));
            i = next_i;
        }
        let first_focusable = blocks.iter().position(|&(_, _, f, _)| f);
        let last_focusable = blocks.iter().rposition(|&(_, _, f, _)| f);
        let compute_neighbors = |focused_entry: Option<usize>| -> (Option<usize>, Option<usize>, Option<usize>) {
            let Some(fb) = focused_entry.and_then(|ei| blocks.binary_search_by_key(&ei, |&(s, _, _, _)| s).ok()) else {
                return (None, None, None);
            };
            let prev = blocks[..fb].iter().rposition(|&(_, _, f, _)| f);
            let next = blocks[fb + 1..].iter().position(|&(_, _, f, _)| f).map(|off| fb + 1 + off);
            (Some(fb), prev, next)
        };
        let mut focus = crate::controls::VirtualFocusPass::begin(ui, focus_id);
        let (mut focused_block, mut prev_of_focused, mut next_of_focused) = compute_neighbors(focus.focused_row());
        for (block_idx, &(i, next_i, _, has_user_before)) in blocks.iter().enumerate() {
            let entry_ctx = EntryContext { tools_scope, i, next_i, last_user, last_changes, has_user_before };
            let entry_id = entry_ctx.entry_id();
            let streaming = self.running && matches!(self.entries[i], Entry::Assistant(_)) && next_i == self.entries.len();
            let fp = (!streaming).then(|| self.entry_fingerprint(&disclosures, entry_ctx));
            let keep_for_focus = focus.needs_exact_row(i)
                || (!accessible
                    && (Some(block_idx) == first_focusable
                        || Some(block_idx) == last_focusable
                        || focused_block.is_some_and(|fb| block_idx == fb || block_idx + 1 == fb || fb + 1 == block_idx)
                        || Some(block_idx) == prev_of_focused
                        || Some(block_idx) == next_of_focused));
            let y0 = ui.cursor().min.y;
            if !keep_for_focus
                && let Some(fp) = fp
                && let Some(&(cached_fp, delta)) = cache.heights.get(&i)
                && cached_fp == fp
            {
                if delta <= 0.0 {
                    continue;
                }
                if y0 + delta < clip.min.y || y0 > clip.max.y {
                    let start_candidate = focus.begin_row(ui);
                    let (_, rect) = ui.allocate_space(vec2(width, (delta - item_spacing_y).max(0.0)));
                    if accessible {
                        let mut caches = EntryCaches { md: &mut md_cache, disclosures: &mut disclosures };
                        self.offscreen_entry_a11y(ui, entry_ctx, fp, rect, &mut caches, action);
                        if focus.end_placeholder_row(ui, i, start_candidate, rect) {
                            (focused_block, prev_of_focused, next_of_focused) = compute_neighbors(focus.focused_row());
                        }
                    }
                    continue;
                }
            }
            let x0 = ui.cursor().min.x;
            let start_candidate = focus.begin_row(ui);
            let trailing_space = ui
                .scope_builder(egui::UiBuilder::new().scope_id(entry_id), |ui| match &self.entries[i] {
                    Entry::Tool { .. } => {
                        // Consecutive tool calls read as one line of work, opened on demand.
                        if let Some(layers) = tool_group(ui, &mut disclosures, entry_id, t, i, &self.entries[i..next_i]) {
                            *action = Some(Action::ShowLayers(layers));
                        }
                        8.0
                    }
                    Entry::User(text) => {
                        user_bubble(ui, t, entry_id.with("user-text"), text);
                        if Some(i) == last_user && !self.running {
                            ui.add_space(10.0);
                            inset(ui, |ui| {
                                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                    if quiet_button_id(ui, t, entry_id.with("edit"), tr("Edit"), tr("Put this request back in the box to change it"))
                                    {
                                        *action = Some(Action::EditLast);
                                    }
                                });
                            });
                            4.0
                        } else {
                            10.0
                        }
                    }
                    Entry::Refs { layers, images, skills } => {
                        if let Some(id) = refs_row(ui, t, entry_id, layers, images, skills) {
                            *action = Some(Action::SelectLayer(id));
                        }
                        4.0
                    }
                    Entry::Assistant(text) => {
                        let parts = md_cache.get_or_parse(i, fp, text);
                        if let Some(code) = assistant_text(ui, t, entry_id, &parts) {
                            *action = Some(Action::CopyText(code));
                        }
                        if !streaming {
                            ui.add_space(10.0);
                            inset(ui, |ui| {
                                if quiet_button_id(ui, t, entry_id.with("copy"), tr("Copy"), tr("Copy this answer")) {
                                    *action = Some(Action::CopyText(text.clone()));
                                }
                            });
                            6.0
                        } else {
                            10.0
                        }
                    }
                    Entry::Note(text) => {
                        note(ui, t, entry_id.with("note"), text);
                        8.0
                    }
                    Entry::Stats { secs, tokens } => {
                        inset(ui, |ui| {
                            let text = stats_line(*secs, *tokens);
                            let resp = ui.add(
                                crate::controls::Caption::new(RichText::new(&text).font(regular(9.5)).color(t.text_tertiary))
                                    .id(entry_id.with("stats")),
                            );
                            a11y::label(&resp, &text);
                        });
                        6.0
                    }
                    entry @ Entry::Changes { .. } => {
                        let state = ChangesRowState {
                            i,
                            entry_id,
                            can_undo: self.can_undo_with(i, last_changes),
                            can_redo: self.can_redo(i),
                            read_only: self.read_only,
                        };
                        if let Some(a) = changes_row(ui, t, entry, state) {
                            *action = Some(a);
                        }
                        8.0
                    }
                    Entry::Exports { assets, jobs, .. } => {
                        if exports_card(ui, &mut disclosures, entry_id, t, &offer_rows(assets, jobs.as_deref()), i) {
                            *action = Some(Action::ExportAssets(i));
                        }
                        6.0
                    }
                    Entry::Code { language, code } => {
                        let ids =
                            CodeBlockIds { lang: entry_id.with("code-lang"), copy: entry_id.with("code-copy"), body: entry_id.with("code-body") };
                        if let Some(text) = inset(ui, |ui| code_block(ui, t, ids, language, code, i)) {
                            *action = Some(Action::CopyText(text));
                        }
                        0.0
                    }
                    Entry::ReadOnly => 0.0,
                    Entry::Error(text) => {
                        match error_card(ui, t, entry_id, text, !self.running && has_user_before) {
                            Some(true) => *action = Some(Action::Retry(i)),
                            Some(false) => *action = Some(Action::OpenSettings),
                            None => {}
                        }
                        8.0
                    }
                })
                .inner;
            if trailing_space > 0.0 {
                ui.add_space(trailing_space);
            }
            let y1 = ui.cursor().min.y;
            let entry_rect = egui::Rect::from_min_max(pos2(x0, y0), pos2(x0 + width, (y1 - trailing_space).max(y0)));
            if focus.end_row(ui, i, start_candidate, entry_rect) {
                (focused_block, prev_of_focused, next_of_focused) = compute_neighbors(focus.focused_row());
            }
            if let Some(fp) = fp {
                let delta = (y1 - y0).max(0.0);
                cache.heights.insert(i, (fp, delta));
            }
        }
        focus.finish(ui);
        cache.heights.retain(|&idx, _| idx < self.entries.len());
        md_cache.parsed.retain(|&idx, _| idx < self.entries.len());
        disclosures.tool_groups.retain(|&idx| idx < self.entries.len());
        disclosures.tool_raw.retain(|&(start, _)| start < self.entries.len());
        disclosures.offers.retain(|&idx| idx < self.entries.len());
        ui.data_mut(|d| {
            d.insert_temp(cache_id, cache);
            d.insert_temp(md_cache_id, md_cache);
            d.insert_temp(disclosures_id, disclosures);
        });
        for (i, a) in self.approvals.iter().enumerate() {
            approval_ui(ui, t, i, a, action);
        }
        if self.running {
            let base = tr("Working…");
            let secs = self.turn_started.map_or(0, |t0| t0.elapsed().as_secs());
            let elapsed = if secs < 60 { trf("{n} s", &[("n", &secs)]) } else { trf("{m} min {s} s", &[("m", &(secs / 60)), ("s", &(secs % 60))]) };
            let label = if secs >= 2 { format!("{base} · {elapsed}") } else { base.to_string() };
            inset(ui, |ui| {
                ui.horizontal(|ui| {
                    let side = craft_ui::runtime::env::Env::of(ui).tokens.size.control.md;
                    let (id, rect) = ui.allocate_space(vec2(side, side));
                    if ui.is_rect_visible(rect) {
                        Spinner::new().extent(SpinnerSize::Control).id(id).show_at(ui, rect);
                    }
                    let resp = ui.caption(RichText::new(&label).font(regular(11.0)).color(t.text_secondary));
                    if ui.is_rect_visible(resp.rect) {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                    }
                    a11y::announce(&resp, &label);
                    a11y::describe(&resp, tr("The agent is working on the canvas"));
                });
            });
        }
    }

    fn offscreen_entry_a11y(&self, ui: &Ui, ctx: EntryContext, fp: u64, rect: egui::Rect, caches: &mut EntryCaches<'_>, action: &mut Option<Action>) {
        let slot = OffscreenSlot::new(ctx.entry_id(), rect);
        match &self.entries[ctx.i] {
            Entry::Tool { .. } => {
                offscreen_tool_group_a11y(ui, ctx, &self.entries[ctx.i..ctx.next_i], slot, caches.disclosures, action);
            }
            Entry::User(text) => {
                offscreen_label(ui, slot.rect, slot.entry_id.with("user-text"), text);
                if Some(ctx.i) == ctx.last_user
                    && !self.running
                    && offscreen_button(ui, slot.rect, slot.entry_id.with("edit"), tr("Edit"), true).clicked()
                {
                    *action = Some(Action::EditLast);
                }
            }
            Entry::Refs { layers, images, skills } => {
                offscreen_refs_a11y(ui, layers, images, skills, slot, action);
            }
            Entry::Assistant(text) => {
                let parts = caches.md.get_or_parse(ctx.i, Some(fp), text);
                offscreen_assistant_a11y(ui, text, &parts, slot, action);
            }
            Entry::Note(text) => offscreen_label(ui, slot.rect, slot.entry_id.with("note"), text),
            Entry::Stats { secs, tokens } => offscreen_label(ui, slot.rect, slot.entry_id.with("stats"), &stats_line(*secs, *tokens)),
            entry @ Entry::Changes { .. } => {
                let state = ChangesRowState {
                    i: ctx.i,
                    entry_id: slot.entry_id,
                    can_undo: self.can_undo_with(ctx.i, ctx.last_changes),
                    can_redo: self.can_redo(ctx.i),
                    read_only: self.read_only,
                };
                offscreen_changes_a11y(ui, entry, state, slot, action);
            }
            Entry::Exports { assets, jobs, .. } => {
                offscreen_exports_a11y(ui, ctx, &offer_rows(assets, jobs.as_deref()), slot, caches.disclosures, action);
            }
            Entry::Code { language, code } => {
                let lang_label = if language.is_empty() { tr("Code") } else { language.as_str() };
                offscreen_label(ui, slot.rect, slot.entry_id.with("code-lang"), lang_label);
                if offscreen_button(ui, slot.rect, slot.entry_id.with("code-copy"), tr("Copy"), true).clicked() {
                    *action = Some(Action::CopyText(code.clone()));
                }
                offscreen_selectable_text(ui, slot.rect, slot.entry_id.with("code-body"), tr("Code"), code);
            }
            Entry::Error(text) => {
                offscreen_label(ui, slot.rect, slot.entry_id.with("error-title"), tr("Something went wrong"));
                offscreen_selectable_text(ui, slot.rect, slot.entry_id.with("error-body"), tr("Something went wrong"), text);
                if !self.running
                    && ctx.has_user_before
                    && offscreen_button(ui, slot.rect, slot.entry_id.with("retry"), tr("Try again"), true).clicked()
                {
                    *action = Some(Action::Retry(ctx.i));
                }
                if offscreen_button(ui, slot.rect, slot.entry_id.with("settings"), tr("Check the connection"), true).clicked() {
                    *action = Some(Action::OpenSettings);
                }
            }
            Entry::ReadOnly => {}
        }
    }

    fn entry_has_focusable(&self, i: usize, next_i: usize, last_user: Option<usize>, last_changes: Option<usize>) -> bool {
        match &self.entries[i] {
            Entry::Tool { .. } | Entry::Code { .. } | Entry::Error(_) => true,
            Entry::Exports { assets, jobs, .. } => match jobs.as_deref() {
                Some(jobs) => !jobs.is_empty(),
                None => !assets.is_empty(),
            },
            Entry::User(_) => Some(i) == last_user && !self.running,
            Entry::Refs { layers, skills, .. } => !layers.is_empty() || !skills.is_empty(),
            Entry::Assistant(text) => {
                let streaming = self.running && next_i == self.entries.len();
                !streaming || text.lines().any(|l| l.trim_start().starts_with("```"))
            }
            Entry::Changes { layers, steps, undone, .. } => {
                if *undone {
                    self.can_redo(i)
                } else {
                    !layers.is_empty() || (*steps > 0 && self.can_undo_with(i, last_changes))
                }
            }
            Entry::Note(_) | Entry::Stats { .. } | Entry::ReadOnly => false,
        }
    }

    fn entry_fingerprint(&self, disclosures: &ChatDisclosures, ctx: EntryContext) -> u64 {
        let EntryContext { i, next_i, last_user, last_changes, has_user_before, .. } = ctx;
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match &self.entries[i] {
            Entry::Tool { .. } => {
                0u8.hash(&mut h);
                (next_i - i).hash(&mut h);
                let open = disclosures.tool_groups.contains(&i);
                open.hash(&mut h);
                for (step_idx, e) in self.entries[i..next_i].iter().enumerate() {
                    if let Entry::Tool { title, step_title, label, summary, step_summary, raw, state, layers } = e {
                        std::mem::discriminant(state).hash(&mut h);
                        let shown_title = render_step_title(title, step_title.as_ref(), label, step_summary.as_ref(), summary, *state);
                        shown_title.hash(&mut h);
                        if open {
                            let shown_summary = render_step_summary(title, step_summary.as_ref(), summary, raw, *state);
                            let shown_raw = if raw.is_empty() && step_summary.is_none() && shown_summary != *summary {
                                format!("{title}\n{summary}")
                            } else {
                                raw.clone()
                            };
                            shown_summary.hash(&mut h);
                            layers.len().hash(&mut h);
                            let show_raw = disclosures.tool_raw.contains(&(i, step_idx));
                            show_raw.hash(&mut h);
                            shown_raw.hash(&mut h);
                        }
                    }
                }
            }
            Entry::User(text) => {
                1u8.hash(&mut h);
                text.hash(&mut h);
                (Some(i) == last_user && !self.running).hash(&mut h);
            }
            Entry::Refs { layers, images, skills } => {
                2u8.hash(&mut h);
                layers.len().hash(&mut h);
                for l in layers {
                    l.id.hash(&mut h);
                    l.name.hash(&mut h);
                }
                images.hash(&mut h);
                skills.hash(&mut h);
            }
            Entry::Assistant(text) => {
                3u8.hash(&mut h);
                text.hash(&mut h);
            }
            Entry::Note(text) => {
                4u8.hash(&mut h);
                text.hash(&mut h);
            }
            Entry::Stats { secs, tokens } => {
                5u8.hash(&mut h);
                secs.hash(&mut h);
                tokens.hash(&mut h);
            }
            Entry::Changes { layers, steps, undone, live, .. } => {
                6u8.hash(&mut h);
                layers.len().hash(&mut h);
                steps.hash(&mut h);
                undone.hash(&mut h);
                live.hash(&mut h);
                self.can_undo_with(i, last_changes).hash(&mut h);
                self.can_redo(i).hash(&mut h);
                self.read_only.hash(&mut h);
            }
            Entry::Exports { assets, jobs, .. } => {
                7u8.hash(&mut h);
                let open = disclosures.offers.contains(&i);
                open.hash(&mut h);
                match jobs.as_deref() {
                    Some(jobs) => {
                        1u8.hash(&mut h);
                        jobs.len().hash(&mut h);
                        for (_, _, file, setting) in jobs {
                            file.hash(&mut h);
                            setting.format.label().hash(&mut h);
                            setting.size.label().hash(&mut h);
                        }
                    }
                    None => {
                        0u8.hash(&mut h);
                        assets.len().hash(&mut h);
                        for a in assets {
                            a.name.hash(&mut h);
                            a.exports.hash(&mut h);
                        }
                    }
                }
            }
            Entry::Code { language, code } => {
                8u8.hash(&mut h);
                language.hash(&mut h);
                code.hash(&mut h);
            }
            Entry::ReadOnly => {
                9u8.hash(&mut h);
            }
            Entry::Error(text) => {
                10u8.hash(&mut h);
                text.hash(&mut h);
                (!self.running && has_user_before).hash(&mut h);
            }
        }
        h.finish()
    }

    fn composer(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        // Stable id taken before conditional banners (error, queued requests, chips) so picking a
        // model keeps the chip's identity for popup dismissal and keyboard focus restoration.
        let model_chip_id = ui.scope_id().with("agent-model-chip");
        ui.add_space(6.0);
        if self.read_only {
            inset(ui, |ui| {
                let text = tr("Developer Mode: the agent reads the design and gives code, but doesn't change it.");
                let resp = ui.caption(RichText::new(text).font(regular(10.0)).color(t.text_secondary));
                a11y::label(&resp, text);
            });
            ui.add_space(4.0);
        }
        if let Some(e) = &self.error {
            inset(ui, |ui| {
                crate::controls::error_notice(ui, e.as_str());
            });
            ui.add_space(4.0);
        }
        for (i, (q, _)) in self.queue.iter().enumerate() {
            inset(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.caption(RichText::new(tr("Queued")).font(semibold(10.0)).color(t.text_secondary));
                    let shown = widgets::elide_font(ui, q, (ui.available_width() - 30.0).max(40.0), regular(10.5));
                    ui.caption(RichText::new(shown).font(regular(10.5)).color(t.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_x(ui, t, &trf("Remove queued request: {text}", &[("text", q)])) {
                            *action = Some(Action::Unqueue(i));
                        }
                    });
                });
            });
        }
        if !self.queue.is_empty() {
            ui.add_space(4.0);
        }
        inset(ui, |ui| {
            egui::Frame::NONE
                .fill(t.field)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin { left: 10, right: 8, top: 8, bottom: 6 })
                .show(ui, |ui| {
                    // What goes with the request: the selected layers and attached images.
                    let layers: Vec<&(LayerRef, icons::Icon)> = self.selection.iter().filter(|(l, _)| !self.excluded.contains(&l.id)).collect();
                    let mentioned: Vec<&(LayerRef, icons::Icon)> =
                        self.mentioned.iter().filter(|(m, _)| !layers.iter().any(|(l, _)| l.id == m.id)).collect();
                    if !layers.is_empty() || !mentioned.is_empty() || !self.images.is_empty() || !self.picked_skills.is_empty() {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                            for (l, icon) in layers.iter().take(4) {
                                match layer_chip(ui, t, &l.name, *icon, true) {
                                    ChipClick::Body => *action = Some(Action::SelectLayer(l.id)),
                                    ChipClick::Remove => *action = Some(Action::Exclude(l.id)),
                                    ChipClick::None => {}
                                }
                            }
                            if layers.len() > 4 {
                                let more = trf("+{count} more", &[("count", &(layers.len() - 4))]);
                                ui.caption(RichText::new(more).font(regular(10.0)).color(t.text_secondary));
                            }
                            for name in &self.picked_skills {
                                match layer_chip(ui, t, &format!("/{name}"), icons::Icon::Library, true) {
                                    ChipClick::Remove => *action = Some(Action::Unskill(name.clone())),
                                    ChipClick::Body | ChipClick::None => {}
                                }
                            }
                            for (l, icon) in &mentioned {
                                match layer_chip(ui, t, &format!("@{}", l.name), *icon, true) {
                                    ChipClick::Body => *action = Some(Action::SelectLayer(l.id)),
                                    ChipClick::Remove => *action = Some(Action::Unmention(l.id)),
                                    ChipClick::None => {}
                                }
                            }
                            for (i, img) in self.images.iter().enumerate() {
                                if image_chip(ui, t, img) {
                                    *action = Some(Action::RemoveImage(i));
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                    // Requests for what is selected, and for an attached screenshot: all of them
                    // edit, so Developer Mode offers none.
                    if self.ready() && !self.running && self.draft.trim().is_empty() && !self.read_only {
                        let asks: &[&str] = if self.images.is_empty() && !layers.is_empty() { selection_asks(self.sel_kind) } else { &[] };
                        if !self.images.is_empty() || !asks.is_empty() {
                            if !self.images.is_empty() {
                                let label = tr("Rebuild as editable layers");
                                let resp = pill(ui, t, label, true);
                                a11y::named_button(&resp, label);
                                if resp.on_hover_text(tr("Recreate the attached screenshot as layers with auto layout")).clicked() {
                                    *action = Some(Action::Rebuild);
                                }
                            }
                            for ask in asks {
                                if ask_row(ui, t, tr(ask)) {
                                    *action = Some(Action::SendText(tr(ask).to_string()));
                                }
                            }
                            // Any selection: name its default-named layers after their content.
                            if !asks.is_empty() && ask_row(ui, t, tr(RENAME_ASK)) {
                                *action = Some(Action::RenameLayers);
                            }
                            ui.add_space(4.0);
                        }
                    }
                    // A description typed: draw it as an editable icon instead of sending it.
                    if !self.read_only && self.ready() && !self.running && self.images.is_empty() && !self.draft.trim().is_empty() {
                        let label = tr(VECTOR_ASK);
                        let resp = pill(ui, t, label, true);
                        a11y::named_button(&resp, label);
                        let hint = tr("Draw the description as an icon whose points and strokes stay editable, without sending it to the agent");
                        if resp.on_hover_text(hint).clicked() {
                            *action = Some(Action::GenerateVector(self.draft.trim().to_string()));
                        }
                        ui.add_space(4.0);
                    }
                    // The tone dial for selected text, beside the Rewrite request. It shows without
                    // a model too, to say what it needs.
                    if self.sel_kind == SelKind::Text
                        && !layers.is_empty()
                        && self.images.is_empty()
                        && !self.running
                        && self.draft.trim().is_empty()
                        && !self.read_only
                    {
                        let ready = self.ready();
                        if let Some(a) = tone_dial(ui, t, &mut self.tone, ready) {
                            *action = Some(a);
                        }
                        ui.add_space(4.0);
                    }
                    let id = ui.scope_id().with("agent-composer");
                    self.composer_id = Some(id);
                    // The layers an @ names, or the skills a / names: arrows move, Enter or Tab
                    // picks, Escape closes.
                    let naming_layers = self.mention.is_some() && !self.mention_hits.is_empty();
                    let rows: Vec<(icons::Icon, String, String)> = if naming_layers {
                        self.mention_hits.iter().map(|h| (h.icon, h.layer.name.clone(), tr(h.kind).to_string())).collect()
                    } else if self.slash.is_some() {
                        self.slash_hits
                            .iter()
                            .filter_map(|i| self.skills.get(*i))
                            .map(|s| (icons::Icon::Library, s.name.clone(), s.description.clone()))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let pick = |i: usize| if naming_layers { Action::Mention(i) } else { Action::PickSkill(i) };
                    let listing = !rows.is_empty() && self.composer_focused;
                    if listing {
                        self.mention_pick = self.mention_pick.min(rows.len() - 1);
                        let n = rows.len();
                        let key = |ui: &mut Ui, k: egui::Key| ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));
                        if key(ui, egui::Key::ArrowDown) {
                            self.mention_pick = (self.mention_pick + 1) % n;
                        }
                        if key(ui, egui::Key::ArrowUp) {
                            self.mention_pick = (self.mention_pick + n - 1) % n;
                        }
                        if key(ui, egui::Key::Enter) || key(ui, egui::Key::Tab) {
                            *action = Some(pick(self.mention_pick));
                        }
                        if key(ui, egui::Key::Escape) {
                            self.mention_closed = self.mention.as_ref().or(self.slash.as_ref()).map(|(at, _)| *at);
                        }
                        if let Some(i) = mention_list(ui, t, &rows, self.mention_pick) {
                            *action = Some(pick(i));
                        }
                        ui.add_space(4.0);
                    }
                    let hint =
                        if self.ready() { tr("Describe what to design… @ names a layer, / adds a skill") } else { tr("Connect a model to start") };
                    let response = ui.add_enabled(
                        self.ready(),
                        egui::TextEdit::multiline(&mut self.draft)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .desired_rows(2)
                            .desired_width(ui.available_width())
                            .hint_text(hint)
                            .font(regular(12.0)),
                    );
                    crate::shortcuts::release_field_for_save(&response);
                    self.composer_focused = response.has_focus();
                    // Which @ is being typed, from the cursor.
                    let cursor = egui::TextEdit::load_state(ui.ctx(), id).and_then(|s| s.cursor.char_range()).map(|r| r.primary.index.0);
                    let cursor = cursor.filter(|_| response.has_focus());
                    let typed = cursor.and_then(|c| token_query(&self.draft, c, '@'));
                    let slashed = cursor.and_then(|c| token_query(&self.draft, c, '/'));
                    let anchor = |q: &Option<(usize, String)>| q.as_ref().map(|(at, _)| *at);
                    if anchor(&typed).or(anchor(&slashed)) != anchor(&self.mention).or(anchor(&self.slash)) {
                        self.mention_pick = 0;
                    }
                    self.mention = typed.filter(|(at, _)| self.mention_closed != Some(*at));
                    self.slash = slashed.filter(|(at, _)| self.mention_closed != Some(*at));
                    if self.mention.is_none() && self.slash.is_none() && typed_closed_gone(&self.draft, self.mention_closed) {
                        self.mention_closed = None;
                    }
                    if std::mem::take(&mut self.focus_composer) && self.ready() {
                        response.request_focus();
                    }
                    if !listing && response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift) {
                        // The newline the key typed is not part of the request.
                        self.draft = self.draft.trim_end_matches('\n').to_string();
                        *action = Some(Action::Send);
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let attach = pill(ui, t, "+", false);
                        a11y::menu_button(&attach, tr("Attach"), a11y::menu_open(&attach));
                        let attach = attach.on_hover_text(tr("Attach an image or the selection. You can also drop an image on this panel."));
                        let has_selection = !self.selection.is_empty();
                        crate::right::menu_popup(&attach).show(|ui| {
                            if crate::right::menu_item(ui, tr("Paste image from clipboard"), "") {
                                *action = Some(Action::PasteImage);
                                ui.close();
                            }
                            if has_selection && crate::right::menu_item(ui, tr("Attach the selection as an image"), "") {
                                *action = Some(Action::AttachRender);
                                ui.close();
                            }
                            ui.rule();
                            let check = check_mark(self.agents.review, tr("Always check with a screenshot"));
                            let resp = crate::right::menu_row(ui, &check, "", 0.0, |_, _, _| {});
                            a11y::menu_item(&resp, tr("Always check with a screenshot"), "", Some(self.agents.review));
                            if resp
                                .on_hover_text(tr(
                                    "On: after every answer that changed the canvas, the agent takes a screenshot, compares it with the request and fixes what is off (one more request). Off: it takes one only when it decides to.",
                                ))
                                .clicked()
                            {
                                *action = Some(Action::ToggleReview);
                                ui.close();
                            }
                        });
                        self.model_chip(ui, t, model_chip_id, action);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // While the agent works, Enter queues the request; the button stops it.
                            let can_send = self.running || (!self.draft.trim().is_empty() && self.ready());
                            if send_button(ui, t, self.running, can_send) {
                                *action = Some(if self.running { Action::Stop } else { Action::Send });
                            }
                            ui.add_space(2.0);
                            // Developer Mode builds nothing, so it has no versions to choose.
                            if !self.read_only {
                                let v = self.agents.variants.clamp(1, 3);
                                let resp = pill(ui, t, &format!("×{v}"), v > 1);
                                a11y::button(&resp, &trf("Versions: {count}", &[("count", &v)]));
                                if resp.on_hover_text(tr("How many versions of the design to build")).clicked() {
                                    *action = Some(Action::CycleVariants);
                                }
                            }
                            let (label, hint) = if self.auto {
                                (tr("Auto"), tr("Everything runs without asking; files stay in the folders agents may use"))
                            } else {
                                (tr("Ask"), tr("Files and network ask first"))
                            };
                            let resp = pill(ui, t, label, self.auto);
                            a11y::toggle(&resp, tr("Run everything without asking"), self.auto);
                            if resp.on_hover_text(hint).clicked() {
                                *action = Some(Action::ToggleAuto);
                            }
                        });
                    });
                });
        });
        if self.usage.input.saturating_add(self.usage.output) > 0 {
            inset(ui, |ui| {
                ui.add_space(2.0);
                ui.caption(RichText::new(self.usage_line()).font(regular(9.5)).color(t.text_tertiary));
            });
        }
        ui.add_space(8.0);
    }

    /// The connection and model in use; its menu switches either.
    fn model_chip(&mut self, ui: &mut Ui, t: &Tokens, chip_id: egui::Id, action: &mut Option<Action>) {
        let Some(p) = self.agents.active().filter(|p| p.ready()) else {
            let resp = pill(ui, t, tr("Connect a model"), false);
            a11y::named_button(&resp, tr("Connect a model"));
            if resp.clicked() {
                *action = Some(Action::OpenSettings);
            }
            return;
        };
        // The chip names the model (and active thinking effort when non-Auto); a subscription on
        // its default model names the program.
        let base_text = if p.model.is_empty() { p.name.clone() } else { p.model.clone() };
        let active_eff = p.effective_reasoning(&p.model).filter(|r| *r != Reasoning::Auto);
        let text = if let Some(r) = active_eff { format!("{base_text} · {}", reasoning_label(r)) } else { base_text.clone() };
        let full = if p.model.is_empty() { format!("{} · {}", p.name, tr(p.model_label())) } else { format!("{} · {text}", p.name) };
        let max = (ui.available_width() - 108.0).max(74.0);
        let font = regular(10.5);
        // Reserve width for the pill padding (14 px), effort suffix, and chevron before eliding
        // the model name so a long model id never hides the active effort level or overlaps Ask.
        let tail = match active_eff {
            Some(r) => format!(" · {} ▾", reasoning_label(r)),
            None => " ▾".to_string(),
        };
        let tail_w = ui.painter().layout_no_wrap(tail.clone(), font.clone(), egui::Color32::PLACEHOLDER).size().x;
        let shown_base = widgets::elide_font(ui, &base_text, (max - 14.0 - tail_w).max(0.0), font);
        let resp = pill_with_id(ui, Some(chip_id), t, &format!("{shown_base}{tail}"), false);
        a11y::menu_button(&resp, &trf("Model: {model}", &[("model", &full)]), a11y::menu_open(&resp));
        let resp = resp.on_hover_text(&full);
        let current = p.model.clone();
        let cli = p.kind.is_cli();
        let mut models: Vec<(String, Vec<Reasoning>, Option<Reasoning>)> = p
            .models
            .iter()
            .filter(|m| !m.trim().is_empty())
            .map(|m| (m.clone(), p.model_thinking_choices(m).to_vec(), p.effective_reasoning(m)))
            .collect();
        if !current.trim().is_empty() && !models.iter().any(|(id, _, _)| id == &current) {
            models.insert(0, (current.clone(), p.model_thinking_choices(&current).to_vec(), p.effective_reasoning(&current)));
        }
        let has_submenus = models.iter().any(|(_, choices, _)| !choices.is_empty());
        let others: Vec<(usize, String)> = self
            .agents
            .providers
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.agents.active)
            .map(|(i, p)| (i, format!("{} · {}", p.name, if p.model.is_empty() { tr(p.model_label()) } else { p.model.as_str() })))
            .collect();
        let effort_submenu = |ui: &mut Ui, id: &str, is_current: bool, choices: &[Reasoning], eff: Option<Reasoning>, action: &mut Option<Action>| {
            egui::Frame::NONE.inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
                let heading = ui.label(RichText::new(tr("Thinking effort")).font(regular(10.0)).color(t.text_secondary));
                a11y::label(&heading, tr("Thinking effort"));
            });
            for &r in choices {
                if crate::right::menu_check(ui, is_current && eff == Some(r), reasoning_label(r), "") {
                    *action = Some(Action::UseModelReasoning(id.to_string(), r));
                    ui.close();
                }
            }
        };
        let mut rows = |ui: &mut Ui| {
            if cli {
                let is_current = current.is_empty();
                let row = crate::right::menu_check_row(ui, is_current, tr("Default model"), "");
                if is_current {
                    a11y::initial_focus(&row);
                }
                if row.clicked() {
                    *action = Some(Action::UseModel(String::new()));
                    ui.close();
                }
            }
            for (id, choices, eff) in &models {
                let is_current = *id == current;
                if choices.is_empty() {
                    let row = crate::right::menu_check_row(ui, is_current, id, "");
                    if is_current {
                        a11y::initial_focus(&row);
                    }
                    if row.clicked() {
                        *action = Some(Action::UseModel(id.clone()));
                        ui.close();
                    }
                } else {
                    let trail = if is_current { eff.filter(|r| *r != Reasoning::Auto).map(reasoning_label).unwrap_or("") } else { "" };
                    let row = crate::right::submenu_check(ui, is_current, id, trail, |ui| {
                        effort_submenu(ui, id, is_current, choices, *eff, action);
                    });
                    if is_current {
                        a11y::initial_focus(&row);
                    }
                }
            }
            if !others.is_empty() {
                ui.rule();
                for (i, label) in &others {
                    if crate::right::menu_item(ui, label, "") {
                        *action = Some(Action::Use(*i));
                        ui.close();
                    }
                }
            }
            ui.rule();
            if crate::right::menu_item(ui, tr("Manage connections…"), "") {
                *action = Some(Action::OpenSettings);
                ui.close();
            }
        };
        crate::right::menu_popup(&resp).show(|ui| {
            // `menu_popup` already scrolls when tall; an inner ScrollArea interferes with `SubMenu`.
            if has_submenus {
                rows(ui);
            } else {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, rows);
            }
        });
    }

    /// The Connections screen.
    fn settings_ui(&mut self, ui: &mut Ui) -> Option<Action> {
        self.poll();
        let t = Tokens::get(ui.ctx());
        let mut action = None;
        self.header(ui, &mut action);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(8.0);
            if !self.agents.providers.is_empty() {
                section(ui, &t, tr("Connected"));
                for i in 0..self.agents.providers.len() {
                    self.connected_row(ui, &t, i, &mut action);
                }
                ui.add_space(4.0);
                self.advanced_ui(ui, &t, &mut action);
                ui.add_space(10.0);
            }
            self.connections_body(ui, &t, &mut action, true);
            ui.add_space(12.0);
        });
        action
    }

    fn connected_row(&mut self, ui: &mut Ui, t: &Tokens, i: usize, action: &mut Option<Action>) {
        let Some(p) = self.agents.providers.get(i) else { return };
        let active = i == self.agents.active;
        let model = if p.model.is_empty() { tr(p.model_label()).to_string() } else { p.model.clone() };
        let name = p.name.clone();
        inset(ui, |ui| {
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
            let fill = if active {
                t.selected_row
            } else if resp.hovered() {
                t.hover
            } else {
                t.panel
            };
            ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
            let dot = if active { t.success } else { t.text_tertiary };
            ui.painter().circle_filled(pos2(rect.min.x + 12.0, rect.center().y), 3.5, dot);
            let text_w = w - 24.0 - 64.0;
            let n = widgets::elide_font(ui, &name, text_w, semibold(11.5));
            let m = widgets::elide_font(ui, &model, text_w, regular(10.0));
            ui.painter().text(pos2(rect.min.x + 24.0, rect.min.y + 13.0), egui::Align2::LEFT_CENTER, n, semibold(11.5), t.text);
            ui.painter().text(pos2(rect.min.x + 24.0, rect.min.y + 28.0), egui::Align2::LEFT_CENTER, m, regular(10.0), t.text_secondary);
            a11y::list_item(&resp, &format!("{name}, {model}"), active);
            if resp.clicked() && !active {
                *action = Some(Action::Use(i));
            }
            let rr = egui::Rect::from_min_size(pos2(rect.max.x - 60.0, rect.center().y - 10.0), vec2(56.0, 20.0));
            let rresp = ui.interact(rr, ui.scope_id().with(("remove", i)), Sense::click());
            let color = if rresp.hovered() { t.danger } else { t.text_tertiary };
            ui.painter().text(rr.center(), egui::Align2::CENTER_CENTER, tr("Remove"), regular(10.0), color);
            a11y::named_button(&rresp, &trf("Remove {name}", &[("name", &name)]));
            if rresp.clicked() {
                *action = Some(Action::Remove(i));
            }
        });
        ui.add_space(4.0);
    }

    /// Subscriptions first, then API keys.
    fn connections_body(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>, full: bool) {
        if self.cli.is_empty() && self.cli_check.is_none() {
            *action = action.take().or(Some(Action::RefreshCli));
        }
        section(ui, t, tr("Use a subscription"));
        caption(ui, t, tr("Sign in once in the program itself; FigCraft uses that sign-in and never sees it."));
        for s in SUBSCRIPTIONS {
            let status = self.cli_status(s.kind).cloned();
            let connected = self.agents.providers.iter().position(|p| p.kind == s.kind);
            let is_active = connected.is_some_and(|c| c == self.agents.active);
            card(ui, t, s.name, false, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 84.0).max(60.0));
                        ui.caption(RichText::new(s.name).font(semibold(12.0)).color(t.text));
                        ui.caption(RichText::new(tr(s.blurb)).font(regular(10.5)).color(t.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match (&status, is_active) {
                        (_, true) => {
                            ui.caption(RichText::new(format!("✓ {}", tr("In use"))).font(semibold(10.5)).color(t.success));
                        }
                        (Some(CliStatus::Ready(_)), false) => {
                            if primary_button(ui, t, tr("Connect")) {
                                *action = Some(Action::ConnectCli(s.kind));
                            }
                        }
                        (None, _) => {
                            Spinner::new().extent(SpinnerSize::Control).label(tr("Checking…")).show(ui);
                        }
                        _ => {
                            if ui.compact_action(tr("Check again")).clicked() {
                                *action = Some(Action::RefreshCli);
                            }
                        }
                    });
                });
                match &status {
                    Some(CliStatus::Missing) => command_hint(ui, t, tr("Not installed. Install it with:"), s.install_command(cfg!(windows))),
                    Some(CliStatus::SignedOut(_)) => command_hint(ui, t, tr("Installed, not signed in. Sign in with:"), s.login),
                    _ => {}
                }
            });
        }
        ui.add_space(8.0);
        section(ui, t, tr("Use an API key"));
        caption(ui, t, tr("Paste a key and FigCraft picks a model for you. Keys stay in this app's settings, readable only by you."));
        for (i, preset) in PRESETS.iter().enumerate() {
            if !full && !preset.needs_key() {
                continue;
            }
            let open = self.key_card == Some(i);
            let trying = self.trial.as_ref().is_some_and(|(n, _)| *n == i);
            let is_active = self.agents.active().is_some_and(|p| p.name == preset.name && p.kind == preset.kind && p.ready());
            let clicked = card(ui, t, preset.name, !open && preset.needs_key(), |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 84.0).max(60.0));
                        ui.caption(RichText::new(preset.name).font(semibold(12.0)).color(t.text));
                        ui.caption(RichText::new(tr(preset.blurb)).font(regular(10.5)).color(t.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if is_active && !open {
                            ui.caption(RichText::new(format!("✓ {}", tr("In use"))).font(semibold(10.5)).color(t.success));
                        } else if !open && !preset.needs_key() {
                            if trying {
                                Spinner::new().extent(SpinnerSize::Control).label(tr("Checking…")).show(ui);
                            } else if primary_button(ui, t, tr("Connect")) {
                                *action = Some(Action::ConnectKey(i));
                            }
                        } else if !open {
                            ui.caption(RichText::new("›").font(semibold(14.0)).color(t.text_tertiary));
                        }
                    });
                });
                if open {
                    ui.add_space(6.0);
                    let w = ui.available_width();
                    if let Some(v) = widgets::secret_field_named(ui, ui.scope_id().with(("key-field", i)), &self.key_draft, w, tr("API key")) {
                        self.key_draft = v;
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if let Some(url) = preset.key_url {
                            let resp = ui.add(
                                crate::controls::Action::new(RichText::new(tr("Get a key")).font(regular(10.5)).color(t.accent_text)).frame(false),
                            );
                            a11y::link(&resp, tr("Get a key"));
                            if resp.clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if trying {
                                Spinner::new().extent(SpinnerSize::Control).show(ui);
                                ui.caption(RichText::new(tr("Checking…")).font(regular(10.5)).color(t.text_secondary));
                            } else if primary_button(ui, t, tr("Connect")) {
                                *action = Some(Action::ConnectKey(i));
                            }
                        });
                    });
                }
            });
            if clicked && !open && preset.needs_key() {
                self.key_card = Some(i);
                self.key_draft.clear();
                self.error = None;
            }
        }
        if let Some(e) = &self.error {
            ui.add_space(4.0);
            inset(ui, |ui| {
                crate::controls::error_notice(ui, e.as_str());
            });
        }
    }

    /// Settings of the active connection most people never need.
    fn advanced_ui(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        inset(ui, |ui| {
            let label = format!("{} {}", if self.advanced { "▾" } else { "▸" }, tr("Advanced"));
            let resp = ui.add(crate::controls::Action::new(RichText::new(label).font(regular(10.5)).color(t.text_secondary)).frame(false));
            a11y::disclosure(&resp, tr("Advanced"), self.advanced);
            if resp.clicked() {
                self.advanced = !self.advanced;
            }
        });
        if !self.advanced {
            return;
        }
        let mut save = false;
        let active = self.agents.active;
        let Some(p) = self.agents.providers.get_mut(active) else { return };
        let width = (ui.available_width() - PAD * 2.0).max(80.0);
        let field_label = |ui: &mut Ui, text: &str| {
            inset(ui, |ui| {
                ui.caption(RichText::new(text).font(regular(10.0)).color(t.text_secondary));
            });
        };
        if !p.kind.is_cli() {
            field_label(ui, tr("Endpoint"));
            inset(ui, |ui| {
                if let Some(v) = widgets::text_field(ui, ui.scope_id().with("agent-url"), &p.base_url, width, "https://…") {
                    let next = v.trim().trim_end_matches('/').to_string();
                    if next != p.base_url {
                        p.base_url = next;
                        p.model_efforts.clear();
                    }
                    save = true;
                }
            });
            field_label(ui, tr("API key"));
            inset(ui, |ui| {
                if let Some(v) = widgets::secret_field_named(ui, ui.scope_id().with("agent-key"), &p.api_key, width, tr("API key")) {
                    p.api_key = v.trim().to_string();
                    save = true;
                }
            });
        }
        field_label(ui, tr("Model"));
        inset(ui, |ui| {
            let options = p.models.clone();
            if let Some(v) = widgets::combo_field(ui, ui.scope_id().with("agent-model"), &p.model, width, &options) {
                p.model = v.trim().to_string();
                save = true;
            }
        });
        inset(ui, |ui| {
            if ui.compact_action(tr("Refresh the model list")).clicked() {
                *action = Some(Action::FetchModels);
            }
        });
        if !p.kind.is_cli() {
            let supported = p.model_thinking_choices(&p.model).to_vec();
            if !supported.is_empty() {
                field_label(ui, tr("Reasoning"));
                inset(ui, |ui| {
                    let current = tr(p.effective_reasoning(&p.model).unwrap_or_default().label()).to_string();
                    let choices: Vec<String> = supported.iter().map(|r| tr(r.label()).to_string()).collect();
                    if let Some(v) = widgets::combo_field(ui, ui.scope_id().with("agent-reasoning"), &current, width, &choices) {
                        p.reasoning = supported.iter().copied().find(|r| tr(r.label()) == v).unwrap_or_default();
                        save = true;
                    }
                });
            }
            inset(ui, |ui| {
                if ui.check(&mut p.vision, tr("The model reads images")).changed() {
                    save = true;
                }
            });
            field_label(ui, tr("Price per million tokens (for the cost estimate)"));
            inset(ui, |ui| {
                let w = ((width - 8.0) / 2.0).max(40.0);
                let input = fmt_price(p.price_in);
                let output = fmt_price(p.price_out);
                if let Some(v) = widgets::text_field(ui, ui.scope_id().with("agent-price-in"), &input, w, tr("In $/1M")) {
                    p.price_in = v.trim().parse::<f64>().unwrap_or(0.0).max(0.0);
                    save = true;
                }
                if let Some(v) = widgets::text_field(ui, ui.scope_id().with("agent-price-out"), &output, w, tr("Out $/1M")) {
                    p.price_out = v.trim().parse::<f64>().unwrap_or(0.0).max(0.0);
                    save = true;
                }
            });
        }
        inset(ui, |ui| {
            if ui.check(&mut self.agents.review, tr("Look at the canvas after each change")).changed() {
                save = true;
            }
        });
        if save {
            self.push_provider();
        }
    }
}

// ---- Pieces --------------------------------------------------------------------------------

/// Translated label for a thinking / reasoning effort level.
fn reasoning_label(r: Reasoning) -> &'static str {
    match r {
        Reasoning::Auto => tr("Auto"),
        Reasoning::Off => tr("None"),
        Reasoning::Low => tr("Low"),
        Reasoning::Medium => tr("Medium"),
        Reasoning::High => tr("High"),
    }
}

/// Lay `add` out between the panel's side margins.
fn inset<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = (ui.available_width() - PAD * 2.0 + 4.0).max(40.0);
    ui.horizontal(|ui| {
        ui.add_space(PAD - 4.0);
        ui.vertical(|ui| {
            ui.set_width(w);
            add(ui)
        })
        .inner
    })
    .inner
}

fn heading(ui: &mut Ui, t: &Tokens, title: &str, sub: &str) {
    inset(ui, |ui| {
        ui.caption(RichText::new(title).font(semibold(15.0)).color(t.text));
        ui.add_space(2.0);
        ui.caption(RichText::new(sub).font(regular(11.0)).color(t.text_secondary));
    });
    ui.add_space(12.0);
}

fn section(ui: &mut Ui, t: &Tokens, title: &str) {
    inset(ui, |ui| {
        ui.caption(RichText::new(title).font(semibold(11.5)).color(t.text));
    });
    ui.add_space(2.0);
}

fn caption(ui: &mut Ui, t: &Tokens, text: &str) {
    inset(ui, |ui| {
        ui.caption(RichText::new(text).font(regular(10.0)).color(t.text_tertiary));
    });
    ui.add_space(6.0);
}

/// A bordered card; with `clickable`, `true` when it was clicked. A card holding its own buttons
/// is not clickable: its hit area would sit above them.
fn card(ui: &mut Ui, t: &Tokens, name: &str, clickable: bool, add: impl FnOnce(&mut Ui)) -> bool {
    let clicked = card_inner(ui, t, name, clickable, add);
    ui.add_space(6.0);
    clicked
}

fn card_inner(ui: &mut Ui, t: &Tokens, name: &str, clickable: bool, add: impl FnOnce(&mut Ui)) -> bool {
    inset(ui, |ui| {
        let r = egui::Frame::NONE
            .fill(t.panel)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                add(ui);
            });
        if !clickable {
            return false;
        }
        let resp = ui.interact(r.response.rect, ui.scope_id().with(("card", name)), Sense::click());
        a11y::named_button(&resp, name);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        resp.clicked()
    })
}

/// A command to type in a terminal, with a Copy button.
fn command_hint(ui: &mut Ui, t: &Tokens, text: &str, command: &str) {
    ui.add_space(6.0);
    ui.caption(RichText::new(text).font(regular(10.0)).color(t.text_secondary));
    ui.horizontal(|ui| {
        egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
            let shown = widgets::elide_font(ui, command, (ui.available_width() - 60.0).max(40.0), egui::FontId::monospace(10.0));
            ui.caption(RichText::new(shown).font(egui::FontId::monospace(10.0)).color(t.text));
        });
        if ui.compact_action(tr("Copy")).on_hover_text(command).clicked() {
            ui.ctx().copy_text(command.to_string());
        }
    });
}

fn primary_button(ui: &mut Ui, t: &Tokens, label: &str) -> bool {
    primary_button_with(ui, t, None, label)
}

fn primary_button_id(ui: &mut Ui, t: &Tokens, id: egui::Id, label: &str) -> bool {
    primary_button_with(ui, t, Some(id), label)
}

fn primary_button_with(ui: &mut Ui, t: &Tokens, id: Option<egui::Id>, label: &str) -> bool {
    let font = semibold(10.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, t.accent_on);
    let pad = ui.spacing().button_padding;
    let size = (galley.size() + 2.0 * pad).max(vec2(0.0, ui.spacing().interact_size.y));
    let (auto_id, rect) = ui.allocate_space(size);
    let resp = ui.interact(rect, id.unwrap_or(auto_id), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() { t.accent_hover } else { t.accent };
        ui.painter().rect(rect, CornerRadius::same(6), fill, Stroke::new(1.0, t.accent_edge), egui::StrokeKind::Inside);
        let pos = rect.center() - galley.size() * 0.5;
        ui.painter().galley(pos, galley, t.accent_on);
    }
    a11y::named_button(&resp, label);
    resp.clicked()
}

/// A small rounded button in the composer's footer; `on` draws it highlighted.
fn pill(ui: &mut Ui, t: &Tokens, label: &str, on: bool) -> egui::Response {
    pill_with_id(ui, None, t, label, on)
}

fn pill_with_id(ui: &mut Ui, id: Option<egui::Id>, t: &Tokens, label: &str, on: bool) -> egui::Response {
    let font = regular(10.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, if on { t.accent_text } else { t.text_secondary });
    let size = vec2(galley.size().x + 14.0, 22.0);
    let (rect, resp) = match id {
        Some(id) => {
            let (_, rect) = ui.allocate_space(size);
            (rect, ui.interact(rect, id, Sense::click()))
        }
        None => ui.allocate_exact_size(size, Sense::click()),
    };
    let fill = if on {
        t.selected_row
    } else if resp.hovered() {
        t.hover
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(11), fill);
    ui.painter().galley(pos2(rect.min.x + 7.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    resp
}

/// The round Send (or Stop) button.
fn send_button(ui: &mut Ui, t: &Tokens, running: bool, enabled: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    let fill = if !enabled {
        t.border
    } else if resp.hovered() {
        t.accent_hover
    } else {
        t.accent
    };
    let edge = if enabled { t.accent_edge } else { egui::Color32::TRANSPARENT };
    ui.painter().circle(rect.center(), 13.0, fill, egui::Stroke::new(1.0, edge));
    if running {
        ui.painter().rect_filled(egui::Rect::from_center_size(rect.center(), vec2(8.0, 8.0)), CornerRadius::same(1), t.accent_on);
    } else {
        icons::paint(ui.painter(), egui::Rect::from_center_size(rect.center(), vec2(14.0, 14.0)), icons::Icon::ChevronUp, t.accent_on);
    }
    let name = if running { tr("Stop") } else { tr("Send") };
    a11y::named_button(&resp, name);
    if !enabled {
        a11y::disabled(&resp);
    }
    resp.on_hover_text(name).clicked()
}

fn check_mark(on: bool, label: &str) -> String {
    if on { format!("✓ {label}") } else { format!("   {label}") }
}

fn user_bubble(ui: &mut Ui, t: &Tokens, id: egui::Id, text: &str) {
    inset(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let max = ui.available_width() * 0.85;
            egui::Frame::NONE.fill(t.selected_row).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                ui.set_max_width(max);
                // The bubble sits on the right; its text reads from the left.
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.add(crate::controls::Caption::new(RichText::new(text).font(regular(12.0)).color(t.text)).id(id).wrap());
                });
            });
        });
    });
}

enum AssistantPart {
    Blank,
    Heading(String),
    Bullet(String),
    Paragraph(String),
    Code { lang: String, code: String },
}

#[cfg(test)]
std::thread_local! {
    static MARKDOWN_PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Split an answer into text and fenced code blocks.
fn parse_assistant_markdown(text: &str) -> Vec<AssistantPart> {
    #[cfg(test)]
    MARKDOWN_PARSE_COUNT.with(|c| c.set(c.get() + 1));
    let mut parts = Vec::new();
    let mut code: Option<(String, Vec<&str>)> = None;
    for line in text.trim().lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            match code.take() {
                Some((lang, lines)) => parts.push(AssistantPart::Code { lang, code: lines.join("\n") }),
                None => code = Some((rest.trim().to_string(), Vec::new())),
            }
            continue;
        }
        if let Some((_, lines)) = &mut code {
            lines.push(line);
            continue;
        }
        if trimmed.is_empty() {
            parts.push(AssistantPart::Blank);
            continue;
        }
        let clean = |s: &str| s.replace("**", "").replace('`', "");
        if let Some(h) = trimmed.strip_prefix("### ").or(trimmed.strip_prefix("## ")).or(trimmed.strip_prefix("# ")) {
            parts.push(AssistantPart::Heading(clean(h)));
        } else if let Some(b) = trimmed.strip_prefix("- ").or(trimmed.strip_prefix("* ")) {
            parts.push(AssistantPart::Bullet(clean(b)));
        } else {
            parts.push(AssistantPart::Paragraph(clean(trimmed)));
        }
    }
    // A block still streaming (no closing fence yet).
    if let Some((lang, lines)) = code {
        parts.push(AssistantPart::Code { lang, code: lines.join("\n") });
    }
    parts
}

/// The agent's answer, with light Markdown (headings, bullets, bold) made plain and fenced code in
/// its own box with Copy. Returns the code whose Copy was clicked.
fn assistant_text(ui: &mut Ui, t: &Tokens, entry_id: egui::Id, parts: &[AssistantPart]) -> Option<String> {
    let mut copy = None;
    inset(ui, |ui| {
        let mut blocks = 0;
        for (part_idx, part) in parts.iter().enumerate() {
            match part {
                AssistantPart::Blank => ui.add_space(5.0),
                AssistantPart::Heading(body) => {
                    ui.add(
                        crate::controls::Caption::new(RichText::new(body).font(semibold(12.5)).color(t.text))
                            .id(entry_id.with(("part", part_idx)))
                            .wrap(),
                    );
                }
                AssistantPart::Bullet(body) => {
                    let font = regular(12.0);
                    ui.horizontal_top(|ui| {
                        ui.add(
                            crate::controls::Caption::new(RichText::new("•").font(font.clone()).color(t.text_secondary))
                                .id(entry_id.with(("part-bullet", part_idx))),
                        );
                        ui.add(
                            crate::controls::Caption::new(RichText::new(body).font(font).color(t.text)).id(entry_id.with(("part", part_idx))).wrap(),
                        );
                    });
                }
                AssistantPart::Paragraph(body) => {
                    ui.add(
                        crate::controls::Caption::new(RichText::new(body).font(regular(12.0)).color(t.text))
                            .id(entry_id.with(("part", part_idx)))
                            .wrap(),
                    );
                }
                AssistantPart::Code { lang, code } => {
                    let ids = CodeBlockIds {
                        lang: entry_id.with(("code-lang", blocks)),
                        copy: entry_id.with(("code-copy", blocks)),
                        body: entry_id.with(("code-body", blocks)),
                    };
                    if let Some(c) = code_block(ui, t, ids, lang, code, blocks) {
                        copy = Some(c);
                    }
                    blocks += 1;
                }
            }
        }
    });
    copy
}

#[derive(Clone, Copy)]
struct CodeBlockIds {
    lang: egui::Id,
    copy: egui::Id,
    body: egui::Id,
}

/// Fenced code: its language and Copy above, the code in monospace, scrolling both ways.
fn code_block(ui: &mut Ui, t: &Tokens, ids: CodeBlockIds, lang: &str, code: &str, n: usize) -> Option<String> {
    let mut copy = None;
    ui.add_space(4.0);
    egui::Frame::NONE.fill(t.field).stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(8)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let label = if lang.is_empty() { tr("Code").to_string() } else { lang.to_string() };
                ui.add(crate::controls::Caption::new(RichText::new(label).font(regular(9.5)).color(t.text_tertiary)).id(ids.lang));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if quiet_button_id(ui, t, ids.copy, tr("Copy"), tr("Copy this code")) {
                        copy = Some(code.to_string());
                    }
                });
            });
            crate::controls::show_nested_scroll_area(
                ui,
                ("agent-code", n, code.len()),
                egui::ScrollArea::both().max_height(320.0).auto_shrink([false, true]),
                [true, true],
                |ui| {
                    craft_ui::text::SelectableText::new(tr("Code"), code).id(ids.body).mono().show(ui);
                },
            );
        },
    );
    ui.add_space(4.0);
    copy
}

/// Translate a structured tool-step title through the UI string catalog, using neutral
/// non-completed phrasing while running or when the step failed so rejected operations never
/// report completed changes.
pub(crate) fn format_step_title(title: &StepTitle, state: ToolState) -> String {
    let completed = state == ToolState::Ok;
    if let Some(s) = format_step_title_item(title, completed) {
        return s;
    }
    format_step_title_action(title, completed)
}

fn format_step_title_item(title: &StepTitle, completed: bool) -> Option<String> {
    Some(match title {
        StepTitle::ReadComments => tr("Read comments").to_string(),
        StepTitle::AddedComment => if completed { tr("Added comment") } else { tr("Add comment") }.to_string(),
        StepTitle::RepliedToComment => if completed { tr("Replied to comment") } else { tr("Reply to comment") }.to_string(),
        StepTitle::ResolvedComment => if completed { tr("Resolved comment") } else { tr("Resolve comment") }.to_string(),
        StepTitle::ReopenedComment => if completed { tr("Reopened comment") } else { tr("Reopen comment") }.to_string(),
        StepTitle::DeletedComment => if completed { tr("Deleted comment") } else { tr("Delete comment") }.to_string(),
        StepTitle::CheckedFilteredCommands(query) => {
            if completed {
                trf("Checked {query} commands", &[("query", query)])
            } else {
                trf("Check {query} commands", &[("query", query)])
            }
        }
        StepTitle::CheckedAvailableCommands => if completed { tr("Checked available commands") } else { tr("Check available commands") }.to_string(),
        StepTitle::InspectedLayerById(id) => {
            if completed {
                trf("Inspected layer #{id}", &[("id", id)])
            } else {
                trf("Inspect layer #{id}", &[("id", id)])
            }
        }
        StepTitle::InspectedLayer => if completed { tr("Inspected layer") } else { tr("Inspect layer") }.to_string(),
        StepTitle::InspectedDocument => if completed { tr("Inspected document") } else { tr("Inspect document") }.to_string(),
        StepTitle::ReadDesignContext => tr("Read design context").to_string(),
        StepTitle::ReadDesignDocuments => tr("Read design documents").to_string(),
        StepTitle::TookScreenshot => if completed { tr("Took screenshot") } else { tr("Take screenshot") }.to_string(),
        StepTitle::CreatedLayerNamed { kind, name } => {
            if completed {
                trf("Created {kind} \"{name}\"", &[("kind", kind), ("name", name)])
            } else {
                trf("Create {kind} \"{name}\"", &[("kind", kind), ("name", name)])
            }
        }
        StepTitle::CreatedLayer { kind } => {
            if completed {
                trf("Created {kind}", &[("kind", kind)])
            } else {
                trf("Create {kind}", &[("kind", kind)])
            }
        }
        StepTitle::UpdatedLayerProperties => if completed { tr("Updated layer properties") } else { tr("Update layer properties") }.to_string(),
        StepTitle::DeletedLayer => if completed { tr("Deleted layer") } else { tr("Delete layer") }.to_string(),
        StepTitle::MovedLayer => if completed { tr("Moved layer") } else { tr("Move layer") }.to_string(),
        _ => return None,
    })
}

fn format_step_title_action(title: &StepTitle, completed: bool) -> String {
    match title {
        StepTitle::BatchCommands(1) => tr("Batch (1 command)").to_string(),
        StepTitle::BatchCommands(n) => trf("Batch ({count} commands)", &[("count", n)]),
        StepTitle::Batch => tr("Batch commands").to_string(),
        StepTitle::ListedAvailableFonts => if completed { tr("Listed available fonts") } else { tr("List available fonts") }.to_string(),
        StepTitle::ReadStyles => tr("Read styles").to_string(),
        StepTitle::ReadVariables => tr("Read variables").to_string(),
        StepTitle::SwitchedPage => if completed { tr("Switched page") } else { tr("Switch page") }.to_string(),
        StepTitle::AddedPage => if completed { tr("Added page") } else { tr("Add page") }.to_string(),
        StepTitle::RanDesignAudit => if completed { tr("Ran design audit") } else { tr("Run design audit") }.to_string(),
        StepTitle::AppliedDesignFixes => if completed { tr("Applied design fixes") } else { tr("Apply design fixes") }.to_string(),
        StepTitle::PreviewedDesignFixes => if completed { tr("Previewed design fixes") } else { tr("Preview design fixes") }.to_string(),
        StepTitle::DesignFixes => tr("Design fixes").to_string(),
        StepTitle::UpdatedDesignReviewSettings => {
            if completed { tr("Updated design review settings") } else { tr("Update design review settings") }.to_string()
        }
        StepTitle::UndidChange => if completed { tr("Undid change") } else { tr("Undo") }.to_string(),
        StepTitle::RedidChange => if completed { tr("Redid change") } else { tr("Redo") }.to_string(),
        StepTitle::Undo => tr("Undo").to_string(),
        StepTitle::Redo => tr("Redo").to_string(),
        StepTitle::CheckingResult => tr("Checking the result").to_string(),
        StepTitle::ExportedSelection => if completed { tr("Exported selection") } else { tr("Export selection") }.to_string(),
        StepTitle::ExportedAssets => if completed { tr("Exported assets") } else { tr("Export assets") }.to_string(),
        StepTitle::ListedAssets => if completed { tr("Listed assets") } else { tr("List assets") }.to_string(),
        StepTitle::LoadedSkillNamed(name) => {
            if completed {
                trf("Loaded skill \"{name}\"", &[("name", name)])
            } else {
                trf("Load skill \"{name}\"", &[("name", name)])
            }
        }
        StepTitle::LoadedSkill => if completed { tr("Loaded skill") } else { tr("Load skill") }.to_string(),
        StepTitle::DesignSystemSkip => tr("Design system: keep whether this file goes without one").to_string(),
        StepTitle::DesignSystemCreate => tr("Design system: make the 00 · Design System page").to_string(),
        StepTitle::DesignSystemRead => tr("Design system: read the 00 · Design System page").to_string(),
        StepTitle::Raw(s) => s.clone(),
        _ => String::new(),
    }
}

/// Translate a structured tool-result summary through the UI string catalog.
pub(crate) fn format_step_summary(summary: &StepSummary) -> String {
    match summary {
        StepSummary::Empty => String::new(),
        StepSummary::BatchOutcomes { succeeded: 0, failed: 0 } => tr("No commands").to_string(),
        StepSummary::BatchOutcomes { succeeded: 1, failed: 0 } => tr("1 command succeeded").to_string(),
        StepSummary::BatchOutcomes { succeeded, failed: 0 } => trf("{count} commands succeeded", &[("count", succeeded)]),
        StepSummary::BatchOutcomes { succeeded: 0, failed: 1 } => tr("1 command failed").to_string(),
        StepSummary::BatchOutcomes { succeeded: 0, failed } => trf("{count} commands failed", &[("count", failed)]),
        StepSummary::BatchOutcomes { succeeded, failed } => {
            trf("{succeeded} succeeded, {failed} failed", &[("succeeded", succeeded), ("failed", failed)])
        }
        StepSummary::Commands(0) => tr("No commands").to_string(),
        StepSummary::Commands(1) => tr("1 command").to_string(),
        StepSummary::Commands(n) => trf("{count} commands", &[("count", n)]),
        StepSummary::DesignFixesPreview(0) => tr("No fixes to apply").to_string(),
        StepSummary::DesignFixesPreview(1) => tr("1 fix previewed").to_string(),
        StepSummary::DesignFixesPreview(n) => trf("{count} fixes previewed", &[("count", n)]),
        StepSummary::DesignFixesApplied(0) => tr("No fixes applied").to_string(),
        StepSummary::DesignFixesApplied(1) => tr("1 fix applied").to_string(),
        StepSummary::DesignFixesApplied(n) => trf("{count} fixes applied", &[("count", n)]),
        StepSummary::DesignFixesTruncated => tr("Review incomplete (layer limit reached)").to_string(),
        StepSummary::AssetsListed(0) => tr("No assets listed").to_string(),
        StepSummary::AssetsListed(1) => tr("1 asset listed").to_string(),
        StepSummary::AssetsListed(n) => trf("{count} assets listed", &[("count", n)]),
        StepSummary::AssetsExported { written: 0, reused: 0 } => tr("No assets exported").to_string(),
        StepSummary::AssetsExported { written: 1, reused: 0 } => tr("1 asset exported").to_string(),
        StepSummary::AssetsExported { written, reused: 0 } => trf("{count} assets exported", &[("count", written)]),
        StepSummary::AssetsExported { written: 0, reused: 1 } => tr("1 asset already up to date").to_string(),
        StepSummary::AssetsExported { written: 0, reused } => trf("{count} assets already up to date", &[("count", reused)]),
        StepSummary::AssetsExported { written, reused } => {
            trf("{written} exported, {reused} up to date", &[("written", written), ("reused", reused)])
        }
        StepSummary::Fonts(0) => tr("No fonts").to_string(),
        StepSummary::Fonts(1) => tr("1 font").to_string(),
        StepSummary::Fonts(n) => trf("{count} fonts", &[("count", n)]),
        StepSummary::Items(0) => tr("No items").to_string(),
        StepSummary::Items(1) => tr("1 item").to_string(),
        StepSummary::Items(n) => trf("{count} items", &[("count", n)]),
        StepSummary::Comments(0) => tr("No comments").to_string(),
        StepSummary::Comments(1) => tr("1 comment").to_string(),
        StepSummary::Comments(n) => trf("{count} comments", &[("count", n)]),
        StepSummary::Screenshot { width, height } => trf("{width}×{height} screenshot", &[("width", width), ("height", height)]),
        StepSummary::Layer { name, dims, children } => match (dims, *children) {
            (Some((width, height)), 1) => trf("\"{name}\" ({width}×{height}, 1 child)", &[("name", name), ("width", width), ("height", height)]),
            (Some((width, height)), c) if c > 1 => {
                trf("\"{name}\" ({width}×{height}, {count} children)", &[("name", name), ("width", width), ("height", height), ("count", &c)])
            }
            (Some((width, height)), _) => trf("\"{name}\" ({width}×{height})", &[("name", name), ("width", width), ("height", height)]),
            (None, 1) => trf("\"{name}\" (1 child)", &[("name", name)]),
            (None, c) if c > 1 => trf("\"{name}\" ({count} children)", &[("name", name), ("count", &c)]),
            _ => format!("\"{name}\""),
        },
        StepSummary::StepsCompleted(0) => tr("No steps completed").to_string(),
        StepSummary::StepsCompleted(1) => tr("1 step completed").to_string(),
        StepSummary::StepsCompleted(n) => trf("{count} steps completed", &[("count", n)]),
        StepSummary::Styles(0) => tr("No styles").to_string(),
        StepSummary::Styles(n) => trn("{n} styles", *n, &[]),
        StepSummary::Variables(0) => tr("No variables").to_string(),
        StepSummary::Variables(n) => trn("{n} variables", *n, &[]),
        StepSummary::Score(score) => trf("Score {score}", &[("score", score)]),
        StepSummary::LayerId(id) => trf("Layer #{id}", &[("id", id)]),
        StepSummary::NothingToUndo => tr("Nothing to undo").to_string(),
        StepSummary::NothingToRedo => tr("Nothing to redo").to_string(),
        StepSummary::LoadedComments => tr("Loaded comments").to_string(),
        StepSummary::LoadedLayerDetails => tr("Loaded layer details").to_string(),
        StepSummary::LoadedFontList => tr("Loaded font list").to_string(),
        StepSummary::Completed => tr("Completed").to_string(),
        StepSummary::Text(t) => t.clone(),
    }
}

/// Resolve a tool step's display title in the current UI language, falling back to legacy stored
/// strings for older saved chats.
pub(crate) fn render_step_title(
    title: &str,
    step_title: Option<&StepTitle>,
    label: &str,
    step_summary: Option<&StepSummary>,
    summary: &str,
    state: ToolState,
) -> String {
    if let Some(step_title) = step_title {
        format_step_title(step_title, state)
    } else if !label.is_empty() {
        label.to_string()
    } else {
        let base = figcraft_agent::step_title(title, None);
        let adjusted = if state == ToolState::Ok {
            if let Some(s) = step_summary { base.for_outcome(s) } else { base.for_outcome(&figcraft_agent::step_summary(title, summary, true)) }
        } else {
            base
        };
        format_step_title(&adjusted, state)
    }
}

/// Resolve a tool step's display summary in the current UI language, falling back to legacy stored
/// strings for older saved chats.
fn render_step_summary(title: &str, step_summary: Option<&StepSummary>, summary: &str, raw: &str, state: ToolState) -> String {
    if let Some(step_summary) = step_summary {
        format_step_summary(step_summary)
    } else if raw.is_empty() && (summary.trim_start().starts_with('{') || summary.trim_start().starts_with('[')) {
        format_step_summary(&figcraft_agent::step_summary(title, summary, state != ToolState::Failed))
    } else {
        summary.to_string()
    }
}

#[derive(Clone, Copy)]
struct EntryContext {
    tools_scope: egui::Id,
    i: usize,
    next_i: usize,
    last_user: Option<usize>,
    last_changes: Option<usize>,
    has_user_before: bool,
}

impl EntryContext {
    fn entry_id(self) -> egui::Id {
        self.tools_scope.with(("chat-entry", self.i))
    }
}

#[derive(Clone, Copy)]
struct OffscreenSlot {
    entry_id: egui::Id,
    rect: egui::Rect,
}

impl OffscreenSlot {
    fn new(entry_id: egui::Id, rect: egui::Rect) -> Self {
        Self { entry_id, rect }
    }
}

#[derive(Clone, Default)]
struct ChatHeightCache {
    width_bits: u32,
    ppp_bits: u32,
    font_rev: Option<egui::epaint::text::FontCacheRevision>,
    heights: std::collections::HashMap<usize, (u64, f32)>,
}

#[derive(Clone, Default)]
struct ChatDisclosures {
    tool_groups: std::collections::HashSet<usize>,
    tool_raw: std::collections::HashSet<(usize, usize)>,
    offers: std::collections::HashSet<usize>,
}

struct EntryCaches<'a> {
    md: &'a mut ChatMarkdownCache,
    disclosures: &'a mut ChatDisclosures,
}

#[derive(Clone, Default)]
struct ChatMarkdownCache {
    parsed: std::collections::HashMap<usize, (u64, usize, Arc<Vec<AssistantPart>>)>,
}

impl ChatMarkdownCache {
    fn get_or_parse(&mut self, index: usize, fp: Option<u64>, text: &str) -> Arc<Vec<AssistantPart>> {
        if let Some(fp) = fp {
            if let Some((cached_fp, cached_len, parts)) = self.parsed.get(&index)
                && *cached_fp == fp
                && *cached_len == text.len()
            {
                return Arc::clone(parts);
            }
            let parts = Arc::new(parse_assistant_markdown(text));
            self.parsed.insert(index, (fp, text.len(), Arc::clone(&parts)));
            parts
        } else {
            Arc::new(parse_assistant_markdown(text))
        }
    }
}

fn offscreen_label(ui: &Ui, rect: egui::Rect, id: egui::Id, text: &str) {
    let resp = ui.interact(rect, id, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
}

fn offscreen_selectable_text(ui: &Ui, rect: egui::Rect, id: egui::Id, label: &str, value: &str) {
    let resp = ui.interact(rect, id, Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label));
    ui.ctx().accesskit_node_builder(resp.id, |n| {
        n.set_label(label);
        n.set_value(value);
    });
}

fn offscreen_button(ui: &Ui, rect: egui::Rect, id: egui::Id, label: &str, enabled: bool) -> egui::Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(rect, id, sense);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    a11y::named_button(&resp, label);
    if !enabled {
        a11y::disabled(&resp);
    }
    resp
}

fn offscreen_disclosure(ui: &Ui, rect: egui::Rect, id: egui::Id, label: &str, open: bool) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    a11y::disclosure(&resp, label, open);
    resp
}

fn offscreen_tool_group_a11y(
    ui: &Ui,
    ctx: EntryContext,
    tools: &[Entry],
    slot: OffscreenSlot,
    disclosures: &mut ChatDisclosures,
    action: &mut Option<Action>,
) {
    let mut open = disclosures.tool_groups.contains(&ctx.i);
    let summary = tool_group_summary(tools);
    if offscreen_disclosure(ui, slot.rect, slot.entry_id.with("tool-toggle"), &summary, open).clicked() {
        open = !open;
        if open {
            disclosures.tool_groups.insert(ctx.i);
        } else {
            disclosures.tool_groups.remove(&ctx.i);
        }
    }
    if !open {
        return;
    }
    for (step_idx, e) in tools.iter().enumerate() {
        let Entry::Tool { title, step_title, label, summary, step_summary, raw, state, layers } = e else { continue };
        let shown_title = render_step_title(title, step_title.as_ref(), label, step_summary.as_ref(), summary, *state);
        let shown_summary = render_step_summary(title, step_summary.as_ref(), summary, raw, *state);
        let shown_raw =
            if raw.is_empty() && step_summary.is_none() && shown_summary != *summary { format!("{title}\n{summary}") } else { raw.clone() };
        let mark = match state {
            ToolState::Running => "…",
            ToolState::Ok => "✓",
            ToolState::Failed => "!",
        };
        offscreen_label(ui, slot.rect, slot.entry_id.with(("tool-state", step_idx)), mark);
        offscreen_label(ui, slot.rect, slot.entry_id.with(("tool-title", step_idx)), &shown_title);
        if !shown_summary.is_empty() {
            let shown: String = shown_summary.chars().take(160).collect();
            offscreen_label(ui, slot.rect, slot.entry_id.with(("tool-summary", step_idx)), &shown);
        }
        if !shown_raw.is_empty() && shown_raw != shown_summary {
            let raw_key = (ctx.i, step_idx);
            let mut show_raw = disclosures.tool_raw.contains(&raw_key);
            let details = tr("Details");
            let hint = if show_raw { tr("Hide raw tool details") } else { tr("Show raw tool details") };
            let details_btn = offscreen_disclosure(ui, slot.rect, slot.entry_id.with(("tool-details-toggle", step_idx)), details, show_raw);
            a11y::describe(&details_btn, hint);
            if details_btn.clicked() {
                show_raw = !show_raw;
                if show_raw {
                    disclosures.tool_raw.insert(raw_key);
                } else {
                    disclosures.tool_raw.remove(&raw_key);
                }
            }
            if show_raw {
                let raw_resp = ui.interact(slot.rect, slot.entry_id.with(("tool-raw-text", step_idx)), Sense::hover());
                raw_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, ui.is_enabled(), tr("Raw tool details")));
                ui.ctx().accesskit_node_builder(raw_resp.id, |n| {
                    n.set_role(egui::accesskit::Role::MultilineTextInput);
                    n.set_label(tr("Raw tool details"));
                    n.set_value(shown_raw.as_str());
                    n.set_read_only();
                });
            }
        }
        if !layers.is_empty()
            && offscreen_button(ui, slot.rect, slot.entry_id.with(("tool-layers", step_idx)), &layer_count(layers.len()), true).clicked()
        {
            *action = Some(Action::ShowLayers(layers.clone()));
        }
    }
}

fn offscreen_refs_a11y(ui: &Ui, layers: &[LayerRef], images: &[String], skills: &[String], slot: OffscreenSlot, action: &mut Option<Action>) {
    for (idx, s) in skills.iter().enumerate().rev() {
        let name = format!("/{s}");
        let _ = offscreen_button(ui, slot.rect, slot.entry_id.with(("skill", idx)), &trf("Layer {name}: select it", &[("name", &name)]), true);
    }
    for (idx, img) in images.iter().enumerate().rev() {
        offscreen_label(ui, slot.rect, slot.entry_id.with(("image", idx)), &trf("Attached image {name}", &[("name", img)]));
    }
    for (idx, l) in layers.iter().enumerate().rev() {
        if offscreen_button(ui, slot.rect, slot.entry_id.with(("layer", idx)), &trf("Layer {name}: select it", &[("name", &l.name)]), true).clicked()
        {
            *action = Some(Action::SelectLayer(l.id));
        }
    }
}

fn offscreen_assistant_a11y(ui: &Ui, text: &str, parts: &[AssistantPart], slot: OffscreenSlot, action: &mut Option<Action>) {
    let mut blocks = 0;
    for (part_idx, part) in parts.iter().enumerate() {
        match part {
            AssistantPart::Blank => {}
            AssistantPart::Heading(body) | AssistantPart::Paragraph(body) => {
                offscreen_label(ui, slot.rect, slot.entry_id.with(("part", part_idx)), body);
            }
            AssistantPart::Bullet(body) => {
                offscreen_label(ui, slot.rect, slot.entry_id.with(("part-bullet", part_idx)), "•");
                offscreen_label(ui, slot.rect, slot.entry_id.with(("part", part_idx)), body);
            }
            AssistantPart::Code { lang, code } => {
                let lang_label = if lang.is_empty() { tr("Code") } else { lang.as_str() };
                offscreen_label(ui, slot.rect, slot.entry_id.with(("code-lang", blocks)), lang_label);
                if offscreen_button(ui, slot.rect, slot.entry_id.with(("code-copy", blocks)), tr("Copy"), true).clicked() {
                    *action = Some(Action::CopyText(code.clone()));
                }
                offscreen_selectable_text(ui, slot.rect, slot.entry_id.with(("code-body", blocks)), tr("Code"), code);
                blocks += 1;
            }
        }
    }
    if offscreen_button(ui, slot.rect, slot.entry_id.with("copy"), tr("Copy"), true).clicked() {
        *action = Some(Action::CopyText(text.to_owned()));
    }
}

fn offscreen_changes_a11y(ui: &Ui, entry: &Entry, state: ChangesRowState, slot: OffscreenSlot, action: &mut Option<Action>) {
    let Entry::Changes { layers, steps, undone, .. } = entry else { return };
    offscreen_label(ui, slot.rect, slot.entry_id.with("changes-status"), &changes_status_text(layers.len(), *undone));
    if !*undone && !layers.is_empty() && offscreen_button(ui, slot.rect, slot.entry_id.with("show"), tr("Show"), true).clicked() {
        *action = Some(Action::ShowLayers(layers.to_vec()));
    }
    if *undone {
        if state.can_redo && offscreen_button(ui, slot.rect, slot.entry_id.with("redo"), tr("Redo"), true).clicked() {
            *action = Some(Action::RedoChanges(state.i));
        }
    } else if *steps > 0 && offscreen_button(ui, slot.rect, slot.entry_id.with("undo"), tr("Undo"), state.can_undo).clicked() {
        *action = Some(Action::UndoChanges(state.i));
    }
}

fn offscreen_exports_a11y(
    ui: &Ui,
    ctx: EntryContext,
    rows: &[String],
    slot: OffscreenSlot,
    disclosures: &mut ChatDisclosures,
    action: &mut Option<Action>,
) {
    let title = if rows.is_empty() { tr("Nothing to export") } else { tr("Ready to export") };
    offscreen_label(ui, slot.rect, slot.entry_id.with("export-title"), title);
    for (idx, line) in rows.iter().take(OFFER_ROWS).enumerate() {
        offscreen_label(ui, slot.rect, slot.entry_id.with(("export-row", idx)), line);
    }
    if rows.len() > OFFER_ROWS {
        let mut open = disclosures.offers.contains(&ctx.i);
        let more = trf("+{count} more", &[("count", &(rows.len() - OFFER_ROWS))]);
        if offscreen_disclosure(ui, slot.rect, slot.entry_id.with("offer-more"), &more, open).clicked() {
            open = !open;
            if open {
                disclosures.offers.insert(ctx.i);
            } else {
                disclosures.offers.remove(&ctx.i);
            }
        }
        if open {
            for (idx, line) in rows[OFFER_ROWS..].iter().enumerate() {
                offscreen_label(ui, slot.rect, slot.entry_id.with(("export-row-more", idx)), line);
            }
        }
    }
    if rows.is_empty() {
        return;
    }
    if offscreen_button(ui, slot.rect, slot.entry_id.with("export"), tr("Export"), true).clicked() {
        *action = Some(Action::ExportAssets(ctx.i));
    }
    offscreen_label(ui, slot.rect, slot.entry_id.with("export-notice"), tr("Nothing is written until you export."));
}

fn tool_group_summary(tools: &[Entry]) -> String {
    let running = tools.iter().any(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
    let failed = tools.iter().filter(|e| matches!(e, Entry::Tool { state: ToolState::Failed, .. })).count();
    if running {
        match tools.iter().rev().find_map(|e| match e {
            Entry::Tool { title, step_title, label, summary, step_summary, state: ToolState::Running, .. } => {
                Some(render_step_title(title, step_title.as_ref(), label, step_summary.as_ref(), summary, ToolState::Running))
            }
            _ => None,
        }) {
            Some(title) => trf("Running {tool}", &[("tool", &title)]),
            None => tr("Working…").to_string(),
        }
    } else if failed > 0 {
        trf("{count} steps, {failed} failed", &[("count", &tools.len()), ("failed", &failed)])
    } else if tools.len() == 1 {
        tr("1 step").to_string()
    } else {
        trf("{count} steps", &[("count", &tools.len())])
    }
}

/// A run of tool calls as one line ("5 steps"), opened to show each.
fn tool_group(ui: &mut Ui, disclosures: &mut ChatDisclosures, entry_id: egui::Id, t: &Tokens, start: usize, tools: &[Entry]) -> Option<Vec<u64>> {
    let mut show = None;
    let running = tools.iter().any(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
    let failed = tools.iter().filter(|e| matches!(e, Entry::Tool { state: ToolState::Failed, .. })).count();
    let mut open = disclosures.tool_groups.contains(&start);
    inset(ui, |ui| {
        let summary = tool_group_summary(tools);
        let (color, mark) = if running {
            (t.text_secondary, "")
        } else if failed > 0 {
            (t.warning, "!")
        } else {
            (t.success, "✓")
        };
        let w = ui.available_width();
        let (_, rect) = ui.allocate_space(vec2(w, 26.0));
        let resp = ui.interact(rect, entry_id.with("tool-toggle"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), t.hover);
        }
        let mut x = rect.min.x + 6.0;
        if running {
            let sr = egui::Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(12.0, 12.0));
            if ui.is_rect_visible(sr) {
                Spinner::new().extent(SpinnerSize::Sm).show_at(ui, sr);
            }
        } else {
            ui.painter().text(pos2(x + 6.0, rect.center().y), egui::Align2::CENTER_CENTER, mark, semibold(11.0), color);
        }
        x += 18.0;
        let shown = widgets::elide_font(ui, &summary, w - 44.0, regular(11.0));
        ui.painter().text(pos2(x, rect.center().y), egui::Align2::LEFT_CENTER, shown, regular(11.0), t.text_secondary);
        let chev = egui::Rect::from_center_size(pos2(rect.max.x - 12.0, rect.center().y), vec2(12.0, 12.0));
        icons::paint(ui.painter(), chev, if open { icons::Icon::ChevronUp } else { icons::Icon::Chevron }, t.icon_secondary);
        a11y::disclosure(&resp, &summary, open);
        if resp.clicked() {
            open = !open;
            if open {
                disclosures.tool_groups.insert(start);
            } else {
                disclosures.tool_groups.remove(&start);
            }
        }
        if open {
            for (step_idx, e) in tools.iter().enumerate() {
                let Entry::Tool { title, step_title, label, summary, step_summary, raw, state, layers } = e else { continue };
                let shown_title = render_step_title(title, step_title.as_ref(), label, step_summary.as_ref(), summary, *state);
                let shown_summary = render_step_summary(title, step_summary.as_ref(), summary, raw, *state);
                let shown_raw =
                    if raw.is_empty() && step_summary.is_none() && shown_summary != *summary { format!("{title}\n{summary}") } else { raw.clone() };
                let (c, m) = match state {
                    ToolState::Running => (t.text_secondary, "…"),
                    ToolState::Ok => (t.success, "✓"),
                    ToolState::Failed => (t.danger, "!"),
                };
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0);
                    ui.add(crate::controls::Caption::new(RichText::new(m).font(semibold(10.0)).color(c)).id(entry_id.with(("tool-state", step_idx))));
                    ui.vertical(|ui| {
                        ui.add(
                            crate::controls::Caption::new(RichText::new(&shown_title).font(semibold(10.5)).color(t.text))
                                .id(entry_id.with(("tool-title", step_idx))),
                        );
                        if !shown_summary.is_empty() {
                            let shown: String = shown_summary.chars().take(160).collect();
                            let sum_color = if *state == ToolState::Failed { t.text } else { t.text_secondary };
                            ui.add(
                                crate::controls::Caption::new(RichText::new(shown).font(regular(10.0)).color(sum_color))
                                    .id(entry_id.with(("tool-summary", step_idx)))
                                    .wrap(),
                            );
                        }
                        if !shown_raw.is_empty() && shown_raw != shown_summary {
                            let raw_key = (start, step_idx);
                            let mut show_raw = disclosures.tool_raw.contains(&raw_key);
                            let details = tr("Details");
                            let toggle_label = format!("{} {details}", if show_raw { "▾" } else { "▸" });
                            let hint = if show_raw { tr("Hide raw tool details") } else { tr("Show raw tool details") };
                            let btn = ui.add(
                                crate::controls::Action::new(RichText::new(toggle_label).font(regular(9.5)).color(t.text_secondary))
                                    .id(entry_id.with(("tool-details-toggle", step_idx)))
                                    .small()
                                    .frame(false),
                            );
                            a11y::disclosure(&btn, details, show_raw);
                            a11y::describe(&btn, hint);
                            if btn.on_hover_text(hint).clicked() {
                                show_raw = !show_raw;
                                if show_raw {
                                    disclosures.tool_raw.insert(raw_key);
                                } else {
                                    disclosures.tool_raw.remove(&raw_key);
                                }
                            }
                            if show_raw {
                                egui::Frame::NONE
                                    .fill(t.field)
                                    .stroke(Stroke::new(1.0, t.border))
                                    .corner_radius(CornerRadius::same(4))
                                    .inner_margin(Margin::same(6))
                                    .show(ui, |ui| {
                                        crate::controls::show_nested_scroll_area(
                                            ui,
                                            ("agent-tool-raw-scroll", start, step_idx),
                                            egui::ScrollArea::both().max_height(160.0).auto_shrink([false, true]),
                                            [true, true],
                                            |ui| {
                                                let mut raw_view = shown_raw.as_str();
                                                let details_resp = ui.add(
                                                    egui::TextEdit::multiline(&mut raw_view)
                                                        .id(entry_id.with(("tool-raw-text", step_idx)))
                                                        .font(egui::FontId::monospace(9.5))
                                                        .text_color(t.text)
                                                        .frame(egui::Frame::NONE)
                                                        .desired_width(ui.available_width())
                                                        .desired_rows(1),
                                                );
                                                ui.ctx().accesskit_node_builder(details_resp.id, |n| {
                                                    n.set_label(tr("Raw tool details"));
                                                    n.set_read_only();
                                                });
                                            },
                                        );
                                    });
                            }
                        }
                        if !layers.is_empty()
                            && quiet_button_id(
                                ui,
                                t,
                                entry_id.with(("tool-layers", step_idx)),
                                &layer_count(layers.len()),
                                tr("Select the layers this step changed and zoom to them"),
                            )
                        {
                            show = Some(layers.clone());
                        }
                    });
                });
            }
        }
    });
    show
}

/// "Show 3 layers": the button that selects what an answer or a step changed.
fn layer_count(n: usize) -> String {
    if n == 1 { tr("Show 1 layer").to_string() } else { trf("Show {count} layers", &[("count", &n)]) }
}

fn changes_status_text(layer_count: usize, undone: bool) -> String {
    if undone {
        tr("Changes undone").to_string()
    } else if layer_count == 0 {
        tr("Changed the file").to_string()
    } else if layer_count == 1 {
        tr("Changed 1 layer").to_string()
    } else {
        trf("Changed {count} layers", &[("count", &layer_count)])
    }
}

#[derive(Clone, Copy)]
struct ChangesRowState {
    i: usize,
    entry_id: egui::Id,
    can_undo: bool,
    can_redo: bool,
    read_only: bool,
}

/// The line after an answer that changed the canvas: what it changed, Show, and Undo or Redo.
fn changes_row(ui: &mut Ui, t: &Tokens, entry: &Entry, state: ChangesRowState) -> Option<Action> {
    let Entry::Changes { layers, steps, undone, .. } = entry else { return None };
    let (steps, undone) = (*steps, *undone);
    let mut picked = None;
    inset(ui, |ui| {
        egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let what = changes_status_text(layers.len(), undone);
                let resp = ui.add(
                    crate::controls::Caption::new(RichText::new(&what).font(regular(10.5)).color(t.text_secondary))
                        .id(state.entry_id.with("changes-status")),
                );
                a11y::label(&resp, &what);
                if !undone
                    && !layers.is_empty()
                    && quiet_button_id(ui, t, state.entry_id.with("show"), tr("Show"), tr("Select the changed layers and zoom to them"))
                {
                    picked = Some(Action::ShowLayers(layers.to_vec()));
                }
                if undone {
                    if state.can_redo && quiet_button_id(ui, t, state.entry_id.with("redo"), tr("Redo"), tr("Bring this answer's changes back")) {
                        picked = Some(Action::RedoChanges(state.i));
                    }
                } else if steps > 0 {
                    let hint = if state.can_undo {
                        tr("Undo every change this answer made")
                    } else if state.read_only {
                        tr("Developer Mode only inspects: switch to Design (Shift+D) to edit")
                    } else {
                        tr("Only the last answer can be undone here, while nothing else changed since. Use Edit > Undo for single steps.")
                    };
                    let resp = ui.add_enabled(
                        state.can_undo,
                        crate::controls::Action::new(RichText::new(tr("Undo")).font(regular(10.0)).color(t.text_tertiary))
                            .id(state.entry_id.with("undo"))
                            .small()
                            .frame(false),
                    );
                    a11y::named_button(&resp, tr("Undo"));
                    if resp.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
                        picked = Some(Action::UndoChanges(state.i));
                    }
                }
            });
        });
    });
    picked
}

/// Most offered assets listed by name; the rest are counted.
const OFFER_ROWS: usize = 8;

/// One row of an offer, wrapped onto more lines rather than cut, so a long name never hides its
/// format.
fn offered_row(ui: &mut Ui, t: &Tokens, id: egui::Id, line: &str) {
    let resp = ui.add(crate::controls::Caption::new(RichText::new(line).font(regular(10.5)).color(t.text_secondary)).id(id).wrap());
    a11y::label(&resp, line);
}

/// The rows an offer card shows: each file Export writes, by the name it gets, with its format
/// and size, once the card is tied to its files (one file: the name its save dialog suggests);
/// until then, each asset and how it exports.
pub(crate) fn offer_rows(assets: &[figcraft_agent::readonly::OfferedAsset], jobs: Option<&[OfferedJob]>) -> Vec<String> {
    let row = |file: &str, s: &figcraft_doc::ExportSetting| format!("{file} · {} {}", s.format.label(), s.size.label());
    match jobs {
        Some([(_, _, file, s)]) => vec![row(suggested_name(file), s)],
        Some(jobs) => jobs.iter().map(|(_, _, file, s)| row(file, s)).collect(),
        None => assets.iter().map(|a| format!("{} · {}", a.name, a.exports.join(", "))).collect(),
    }
}

/// The files the agent offered to export (entry `n`), each with its format and size, and the
/// Export button that writes them: the first few at once, the rest under a header that opens to
/// list every one. `true` when Export was clicked. With no files left, it says so and offers no
/// Export.
fn exports_card(ui: &mut Ui, disclosures: &mut ChatDisclosures, entry_id: egui::Id, t: &Tokens, rows: &[String], n: usize) -> bool {
    let title = if rows.is_empty() { tr("Nothing to export") } else { tr("Ready to export") };
    let mut clicked = false;
    card_inner(ui, t, title, false, |ui| {
        let resp = ui.add(crate::controls::Caption::new(RichText::new(title).font(semibold(11.0)).color(t.text)).id(entry_id.with("export-title")));
        a11y::label(&resp, title);
        ui.add_space(2.0);
        for (idx, line) in rows.iter().take(OFFER_ROWS).enumerate() {
            offered_row(ui, t, entry_id.with(("export-row", idx)), line);
        }
        if rows.len() > OFFER_ROWS {
            let mut open = disclosures.offers.contains(&n);
            let more = trf("+{count} more", &[("count", &(rows.len() - OFFER_ROWS))]);
            let label = format!("{} {more}", if open { "▾" } else { "▸" });
            let resp = ui.add(
                crate::controls::Action::new(RichText::new(label).font(regular(10.0)).color(t.text_secondary))
                    .id(entry_id.with("offer-more"))
                    .small()
                    .frame(false),
            );
            a11y::disclosure(&resp, &more, open);
            if resp.clicked() {
                open = !open;
                if open {
                    disclosures.offers.insert(n);
                } else {
                    disclosures.offers.remove(&n);
                }
            }
            if open {
                crate::controls::show_nested_scroll_area(
                    ui,
                    ("agent-offer-rest", n),
                    egui::ScrollArea::vertical().max_height(200.0),
                    [false, true],
                    |ui| {
                        for (idx, line) in rows[OFFER_ROWS..].iter().enumerate() {
                            offered_row(ui, t, entry_id.with(("export-row-more", idx)), line);
                        }
                    },
                );
            }
        }
        if rows.is_empty() {
            return;
        }
        ui.add_space(6.0);
        clicked = primary_button_id(ui, t, entry_id.with("export"), tr("Export"));
        let notice = tr("Nothing is written until you export.");
        let resp = ui
            .add(crate::controls::Caption::new(RichText::new(notice).font(regular(10.0)).color(t.text_secondary)).id(entry_id.with("export-notice")));
        a11y::label(&resp, notice);
    });
    clicked
}

/// The document with uid `uid`, open in the session.
fn doc_of(session: &figcraft_engine::Session, uid: Option<u64>) -> Option<Arc<figcraft_doc::Document>> {
    let uid = uid?;
    session.docs.iter().find(|d| d.uid == uid).map(|d| d.doc.clone())
}

/// The layers on pages that are new or edited in `after`, at the level a person thinks of: a new
/// card, not each of its children; the edited child, not the frame that only took it in.
pub(crate) fn changed_layers(before: &figcraft_doc::Document, after: &figcraft_doc::Document) -> Vec<u64> {
    use std::collections::{HashMap, HashSet};
    const MAX: usize = 500;
    if std::ptr::eq(before, after) {
        return Vec::new();
    }
    let pages: HashSet<figcraft_doc::NodeId> = after.pages.iter().copied().collect();
    // Each changed layer, and whether it is new.
    let mut changed: Vec<(figcraft_doc::NodeId, bool)> = Vec::new();
    for n in after.nodes() {
        if pages.contains(&n.id) || !after.page_of(n.id).is_some_and(|p| pages.contains(&p)) {
            continue;
        }
        match (before.node_arc(n.id), after.node_arc(n.id)) {
            (None, _) => changed.push((n.id, true)),
            (Some(a), Some(b)) if !Arc::ptr_eq(a, b) && a != b => changed.push((n.id, false)),
            _ => {}
        }
    }
    let is_new: HashMap<figcraft_doc::NodeId, bool> = changed.iter().copied().collect();
    let mut holds_change: HashSet<figcraft_doc::NodeId> = HashSet::new();
    let mut under_new: HashSet<figcraft_doc::NodeId> = HashSet::new();
    for (id, _) in &changed {
        for a in after.ancestors(*id) {
            match is_new.get(&a) {
                Some(true) => {
                    under_new.insert(*id);
                }
                Some(false) => {
                    holds_change.insert(a);
                }
                None => {}
            }
        }
    }
    changed.into_iter().filter(|(id, new)| !under_new.contains(id) && (*new || !holds_change.contains(id))).map(|(id, _)| id.0).take(MAX).collect()
}

fn note(ui: &mut Ui, t: &Tokens, id: egui::Id, text: &str) {
    inset(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.add(crate::controls::Caption::new(RichText::new(text).font(regular(10.5)).color(t.text_tertiary)).id(id));
        });
    });
}

/// A failed turn; `true` when the person asked to check the connection.
/// A failed turn: `Some(true)` to try it again, `Some(false)` to check the connection.
fn error_card(ui: &mut Ui, t: &Tokens, entry_id: egui::Id, text: &str, can_retry: bool) -> Option<bool> {
    let mut picked = None;
    inset(ui, |ui| {
        egui::Frame::NONE
            .fill(t.danger.gamma_multiply(0.08))
            .stroke(Stroke::new(1.0, t.danger.gamma_multiply(0.5)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    crate::controls::Caption::new(RichText::new(tr("Something went wrong")).font(semibold(11.0)).color(t.danger))
                        .id(entry_id.with("error-title")),
                );
                craft_ui::text::SelectableText::new(tr("Something went wrong"), text)
                    .id(entry_id.with("error-body"))
                    .role(craft_ui::style::TypeRole::Caption)
                    .multiline()
                    .show(ui);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if can_retry && ui.add(crate::controls::Action::new(tr("Try again")).id(entry_id.with("retry")).small().frame(false)).clicked() {
                        picked = Some(true);
                    }
                    if ui.add(crate::controls::Action::new(tr("Check the connection")).id(entry_id.with("settings")).small().frame(false)).clicked() {
                        picked = Some(false);
                    }
                });
            });
    });
    picked
}

/// A 24 px icon button's response (for one that opens a menu).
fn icon_response(ui: &mut Ui, icon: icons::Icon, name: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let t = Tokens::get(ui.ctx());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(rect), icon, t.icon);
    a11y::menu_button(&resp, name, a11y::menu_open(&resp));
    resp.on_hover_text(name)
}

/// A small text button in the secondary colour (Copy, Edit) with an explicit widget ID so
/// onscreen and offscreen AccessKit controls keep one stable identity.
fn quiet_button_id(ui: &mut Ui, t: &Tokens, id: egui::Id, label: &str, hint: &str) -> bool {
    let resp = ui.add(crate::controls::Action::new(RichText::new(label).font(regular(10.0)).color(t.text_tertiary)).id(id).small().frame(false));
    a11y::named_button(&resp, label);
    resp.on_hover_text(hint).clicked()
}

/// A tiny × button; `true` when clicked.
fn small_x(ui: &mut Ui, t: &Tokens, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), 7.0, t.hover);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(2.0, t.focus), egui::StrokeKind::Inside);
    }
    icons::paint(ui.painter(), rect.shrink(2.0), icons::Icon::Close, if resp.hovered() { t.text } else { t.icon_secondary });
    a11y::named_button(&resp, name);
    resp.on_hover_text(name).clicked()
}

enum ChipClick {
    None,
    Body,
    Remove,
}

/// A layer's chip: its icon and name; the × (when `removable`) takes it off the request.
fn layer_chip(ui: &mut Ui, t: &Tokens, name: &str, icon: icons::Icon, removable: bool) -> ChipClick {
    layer_chip_with(ui, t, None, name, icon, removable)
}

fn layer_chip_id(ui: &mut Ui, t: &Tokens, id: egui::Id, name: &str, icon: icons::Icon) -> ChipClick {
    layer_chip_with(ui, t, Some(id), name, icon, false)
}

fn layer_chip_with(ui: &mut Ui, t: &Tokens, id: Option<egui::Id>, name: &str, icon: icons::Icon, removable: bool) -> ChipClick {
    let font = regular(10.5);
    let shown = widgets::elide_font(ui, name, 120.0, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, t.text);
    let w = 6.0 + 12.0 + 4.0 + galley.size().x + if removable { 20.0 } else { 8.0 };
    let (auto_id, rect) = ui.allocate_space(vec2(w, 22.0));
    let resp = ui.interact(rect, id.unwrap_or(auto_id), Sense::click());
    let fill = if resp.hovered() { t.hover } else { t.panel };
    ui.painter().rect(rect, CornerRadius::same(6), fill, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    icons::paint(ui.painter(), egui::Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(12.0, 12.0)), icon, t.icon_secondary);
    ui.painter().galley(pos2(rect.min.x + 22.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    a11y::named_button(&resp, &trf("Layer {name}: select it", &[("name", &name)]));
    let mut out = if resp.on_hover_text(tr("Select this layer on the canvas")).clicked() { ChipClick::Body } else { ChipClick::None };
    if removable {
        let xr = egui::Rect::from_center_size(pos2(rect.max.x - 10.0, rect.center().y), vec2(14.0, 14.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(xr));
        if small_x(&mut child, t, &trf("Leave {name} out of the request", &[("name", &name)])) {
            out = ChipClick::Remove;
        }
    }
    out
}

/// An attached image: a thumbnail, its name and its original size; `true` when its × was clicked.
fn image_chip(ui: &mut Ui, t: &Tokens, img: &Attachment) -> bool {
    let font = regular(10.5);
    // Keep the size readable even when the name has to be shortened.
    let suffix = format!(" · {}", crate::dialogs::plugins_ui::size(img.source_bytes));
    let full = format!("{}{suffix}", img.name);
    let reserved = ui.painter().layout_no_wrap(suffix.clone(), font.clone(), t.text).size().x;
    let shown = widgets::elide_font(ui, &img.name, 100.0 - reserved, font.clone());
    let galley = ui.painter().layout_no_wrap(format!("{shown}{suffix}"), font, t.text);
    let w = 4.0 + 16.0 + 4.0 + galley.size().x + 20.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(6), t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let tr_ = egui::Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(16.0, 16.0));
    match &img.thumb {
        Some(tex) => {
            ui.painter().image(tex.id(), tr_, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        None => icons::paint(ui.painter(), tr_, icons::Icon::Image, t.icon_secondary),
    }
    ui.painter().galley(pos2(rect.min.x + 24.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    a11y::image(&resp, &trf("Attached image {name}", &[("name", &full)]));
    resp.on_hover_text(&full);
    let xr = egui::Rect::from_center_size(pos2(rect.max.x - 10.0, rect.center().y), vec2(14.0, 14.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(xr));
    small_x(&mut child, t, &trf("Remove image {name}", &[("name", &full)]))
}

/// An image a past request carried: its name, not clickable.
fn image_name_chip(ui: &mut Ui, t: &Tokens, id: egui::Id, name: &str) {
    let font = regular(10.5);
    let shown = widgets::elide_font(ui, name, 120.0, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, t.text_secondary);
    let (_, rect) = ui.allocate_space(vec2(26.0 + galley.size().x, 22.0));
    let resp = ui.interact(rect, id, Sense::hover());
    ui.painter().rect(rect, CornerRadius::same(6), t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), vec2(12.0, 12.0)),
        icons::Icon::Image,
        t.icon_secondary,
    );
    ui.painter().galley(pos2(rect.min.x + 22.0, rect.center().y - galley.size().y / 2.0), galley, t.text_secondary);
    a11y::label(&resp, &trf("Attached image {name}", &[("name", &name)]));
}

/// What a request carried, above its bubble; the layer clicked, if any.
fn refs_row(ui: &mut Ui, t: &Tokens, entry_id: egui::Id, layers: &[LayerRef], images: &[String], skills: &[String]) -> Option<u64> {
    let mut clicked = None;
    inset(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for (idx, s) in skills.iter().enumerate().rev() {
                let _ = layer_chip_id(ui, t, entry_id.with(("skill", idx)), &format!("/{s}"), icons::Icon::Library);
            }
            for (idx, img) in images.iter().enumerate().rev() {
                image_name_chip(ui, t, entry_id.with(("image", idx)), img);
            }
            for (idx, l) in layers.iter().enumerate().rev() {
                if let ChipClick::Body = layer_chip_id(ui, t, entry_id.with(("layer", idx)), &l.name, icons::Icon::Frame) {
                    clicked = Some(l.id);
                }
            }
        });
    });
    clicked
}

fn approval_ui(ui: &mut Ui, t: &Tokens, index: usize, approval: &Approval, action: &mut Option<Action>) {
    inset(ui, |ui| {
        egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.warning)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                let title = trf("The agent wants to: {reason}", &[("reason", &tr(&approval.reason))]);
                let resp = ui.add(crate::controls::Caption::new(RichText::new(&title).font(semibold(11.0)).color(t.text)).wrap());
                a11y::status(&resp, &title, &approval.name);
                let detail = approval_detail(&approval.args);
                let detail = if detail.is_empty() { approval.name.clone() } else { detail };
                ui.caption(RichText::new(detail).font(egui::FontId::monospace(10.0)).color(t.text_secondary));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, t, tr("Allow")) {
                        *action = Some(Action::Allow(index));
                    }
                    if ui.action(RichText::new(tr("Deny")).font(regular(10.5))).clicked() {
                        *action = Some(Action::Deny(index));
                    }
                });
            },
        );
    });
    ui.add_space(8.0);
}

/// The conversation as saved beside the document.
#[derive(Serialize, Deserialize)]
struct EntriesFile {
    version: u32,
    entries: Vec<Entry>,
}

/// What one request asks for when it builds more than one version.
pub(crate) fn variant_instruction(variants: u8) -> String {
    format!(
        "\n\nBuild {variants} versions of this design side by side: the first exactly as asked, then {} \
alternatives with a different layout or visual direction but the same brief. Give each its own \
frame on the page, 96 px apart, and name them after the design with a number.",
        variants.saturating_sub(1)
    )
}

fn fmt_price(v: f64) -> String {
    if v > 0.0 { format!("{v}") } else { String::new() }
}

/// What an endpoint's refusal means for the person connecting.
pub(crate) fn friendly_error(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    if lower.contains("401")
        || lower.contains("403")
        || lower.contains("unauthorized")
        || lower.contains("invalid api key")
        || lower.contains("invalid x-api-key")
    {
        tr("The provider refused this key. Check that it is copied whole and still active.").to_string()
    } else if lower.contains("connection refused") || lower.contains("connect") && lower.contains("refused") {
        tr("Nothing answered at this address. Is the local model server running?").to_string()
    } else if lower.contains("dns") || lower.contains("resolve") || lower.contains("timed out") || lower.contains("timeout") {
        tr("Can't reach the provider. Check the internet connection and try again.").to_string()
    } else {
        e.to_string()
    }
}

/// The document the panel's conversation belongs to: its path, or its name while unsaved.
fn document_key(app: &FigApp) -> Option<String> {
    let ds = app.session.ds().ok()?;
    let raw = match &ds.path {
        Some(path) => path.clone(),
        None => format!("untitled:{}", ds.doc.name),
    };
    Some(slug(&raw))
}

/// A file-name-safe slug of `raw` with a hash of the whole string, so two files never share a
/// chat by accident.
pub(crate) fn slug(raw: &str) -> String {
    let mut out = String::new();
    for c in raw.chars() {
        if out.len() >= 48 {
            break;
        }
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in raw.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{out}-{hash:016x}")
}

/// What the permission card names: the path or command the tool would use.
pub(crate) fn approval_detail(args: &Value) -> String {
    for key in ["path", "command"] {
        if let Some(v) = args.get(key).filter(|v| !v.is_null()) {
            let text = v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string());
            return format!("{key}: {text}");
        }
    }
    String::new()
}

/// A 24 px icon button.
fn icon_button(ui: &mut Ui, icon: icons::Icon, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
    let t = Tokens::get(ui.ctx());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    icons::paint(ui.painter(), crate::widgets::icon_glyph_rect(rect), icon, t.icon);
    crate::a11y::button(&resp, name);
    resp.on_hover_text(name).clicked()
}

/// The Agent tab, filling the left panel.
pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    prepare(app, ui, &ctx);
    let action = if app.chat.skills_open {
        app.chat.skills_ui(ui)
    } else if app.chat.settings_open {
        app.chat.settings_ui(ui)
    } else {
        app.chat.ui(ui)
    };

    dispatch(app, &ctx, action);
}

/// Each frame before the panel draws: the agent's events, the queue, the selection, what an @ or
/// a / matches, dropped and pasted images, and a worker that ended.
fn prepare(app: &mut FigApp, ui: &mut Ui, ctx: &egui::Context) {
    let path = app.services.agent_config_path();
    app.chat.ensure_loaded(path);
    app.chat.set_read_only(developer_mode(app));
    app.chat.sync_document(document_key(app));
    app.chat.pump();
    let was_running = app.chat.running;
    let events: Vec<ChatEvent> = app.chat.worker.as_ref().map(|w| w.events.try_iter().collect()).unwrap_or_default();
    for e in events {
        let ended = matches!(e, ChatEvent::ToolEnd { .. });
        app.chat.apply(e);
        if ended {
            app.chat.record_step(&app.session);
        }
    }
    bind_offers(app);
    app.chat.finish_turn(&app.session);
    if was_running && !app.chat.running {
        app.chat.save_entries();
    }
    // New chat asked for during the turn opens now that the turn's last events are in.
    if app.chat.pending_new_chat && !app.chat.running {
        app.chat.pending_new_chat = false;
        app.chat.new_conversation();
        app.chat.error = None;
        app.chat.focus_composer = true;
    }
    // The next queued request goes once the turn is over (not after a failure: the person may want
    // to fix the connection first), and only into the file and conversation it was typed in.
    if !app.chat.running && !app.chat.turn_failed && !app.chat.queue.is_empty() && document_key(app) == app.chat.doc_key {
        let (text, read_only) = app.chat.queue.remove(0);
        app.chat.draft = text;
        app.chat.resend_read_only = read_only;
        send(app, ctx);
    }
    refresh_selection(app);
    app.chat.slash_hits = match &app.chat.slash {
        Some((_, q)) => {
            let q = q.to_lowercase();
            app.chat.skills.iter().enumerate().filter(|(_, s)| s.name.to_lowercase().contains(&q)).map(|(i, _)| i).take(8).collect()
        }
        None => Vec::new(),
    };
    app.chat.mention_hits = match (&app.chat.mention, app.session.doc()) {
        (Some((_, q)), Ok(doc)) => mention_candidates(doc, q),
        _ => Vec::new(),
    };
    take_dropped_images(app, ctx, ui.max_rect());
    // A control-channel frame never reads the person's clipboard.
    if app.chat.composer_focused
        && !app.control_synthetic
        && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)) || is_paste_key(e)))
    {
        // Pasting into the composer attaches an image on the clipboard; text pastes as text.
        paste_image(app, ctx, true);
    }

    // A worker whose thread ended (a panic included) must not leave the panel "working" forever.
    if app.chat.worker.as_ref().is_some_and(|w| !w.alive()) {
        if app.chat.running {
            app.chat.note(tr("The agent stopped unexpectedly."));
            app.chat.running = false;
        }
        app.chat.worker = None;
        app.chat.bridge = None;
    }
}

/// What the person did in the panel.
fn dispatch(app: &mut FigApp, ctx: &egui::Context, action: Option<Action>) {
    match action {
        Some(Action::Send) => send(app, ctx),
        Some(Action::SendText(text)) => {
            app.chat.draft = text;
            send(app, ctx);
        }
        Some(Action::SendInPlace(text)) => send_in_place(app, ctx, text),
        Some(Action::Stop) => app.chat.stop_all(),
        Some(Action::UndoChanges(i)) => undo_changes(app, i, true),
        Some(Action::RedoChanges(i)) => undo_changes(app, i, false),
        Some(Action::ShowLayers(ids)) => show_layers(app, &ids),
        Some(Action::ExportAssets(i)) => export_offered(app, i),
        Some(Action::NewChat) => {
            app.chat.stop_all();
            if app.chat.running {
                // The stopped turn's last events still belong to this conversation.
                app.chat.pending_new_chat = true;
            } else {
                app.chat.new_conversation();
                app.chat.error = None;
                app.chat.focus_composer = true;
            }
        }
        Some(Action::SelectLayer(id)) => {
            app.run("select.set", json!({"ids": [id]}));
        }
        Some(Action::Exclude(id)) => app.chat.excluded.push(id),
        Some(Action::Unmention(id)) => app.chat.mentioned.retain(|(l, _)| l.id != id),
        Some(Action::PickSkill(i)) => app.chat.pick_skill(ctx, i),
        Some(Action::Unskill(name)) => app.chat.picked_skills.retain(|n| *n != name),
        Some(Action::OpenSkills) => {
            app.chat.reload_skills();
            app.chat.skills_open = true;
        }
        Some(Action::ToggleReview) => {
            app.chat.agents.review = !app.chat.agents.review;
            app.chat.push_provider();
        }
        Some(Action::Mention(i)) => app.chat.pick_mention(ctx, i),
        Some(Action::Rebuild) => {
            app.chat.draft = tr("Rebuild this screenshot as editable layers").to_string();
            app.chat.hidden = Some(REBUILD_PROMPT.to_string());
            send(app, ctx);
        }
        Some(Action::RenameLayers) => {
            if !crate::menus::dev_mode_refuses(app, RENAME_COMMAND) {
                let ids: Vec<u64> = app.chat.selection.iter().map(|(l, _)| l.id).filter(|id| !app.chat.excluded.contains(id)).collect();
                app.run(RENAME_COMMAND, json!({"ids": ids}));
            }
        }
        // The typed description stays in the composer until the drawing is placed
        // (`generate_vector::place`), so a failure leaves it there to try again.
        Some(Action::GenerateVector(prompt)) => {
            if !crate::menus::dev_mode_refuses(app, VECTOR_COMMAND) {
                app.run(VECTOR_COMMAND, json!({"prompt": prompt}));
            }
        }
        Some(Action::RemoveImage(i)) if i < app.chat.images.len() => {
            app.chat.images.remove(i);
        }
        Some(Action::PasteImage) => paste_image(app, ctx, false),
        Some(Action::AttachRender) => attach_render(app, ctx),
        Some(Action::CopyText(text)) => ctx.copy_text(text),
        Some(Action::EditLast) => {
            if let Some(text) = app.chat.entries.iter().rev().find_map(|e| if let Entry::User(t) = e { Some(t.clone()) } else { None }) {
                app.chat.draft = text;
                app.chat.focus_composer = true;
            }
        }
        Some(Action::Retry(i)) => retry(app, ctx, i),
        Some(Action::Unqueue(i)) if i < app.chat.queue.len() => {
            app.chat.queue.remove(i);
        }
        Some(Action::OpenChat(key)) => {
            if !app.chat.running {
                app.chat.switch_conversation(key);
            }
        }
        Some(Action::DeleteChat(key)) => {
            if !app.chat.running {
                app.chat.delete_conversation(&key);
            }
        }
        Some(Action::OpenSettings) => {
            app.chat.settings_open = true;
            app.chat.refresh_cli(ctx);
        }
        Some(Action::FetchModels) => app.chat.fetch_models(ctx),
        Some(Action::CloseSettings) => {
            app.chat.settings_open = false;
            app.chat.key_card = None;
            app.chat.error = None;
            app.chat.focus_composer = true;
        }
        Some(Action::ToggleAuto) => {
            let auto = app.chat.auto;
            app.chat.set_auto(!auto);
        }
        Some(Action::CycleVariants) => {
            app.chat.agents.variants = match app.chat.agents.variants.clamp(1, 3) {
                1 => 2,
                2 => 3,
                _ => 1,
            };
            app.chat.save();
        }
        Some(Action::Allow(i)) => {
            // Only this card is answered: another call may be waiting for its own.
            if i < app.chat.approvals.len() {
                let _ = app.chat.approvals.remove(i).reply.send(true);
            }
        }
        Some(Action::Deny(i)) => {
            // Only this card is answered: another call may be waiting for its own.
            if i < app.chat.approvals.len() {
                let _ = app.chat.approvals.remove(i).reply.send(false);
            }
        }
        Some(Action::RefreshCli) => {
            app.chat.cli.clear();
            app.chat.refresh_cli(ctx);
        }
        Some(Action::ConnectCli(kind)) => {
            if let Some(preset) = SUBSCRIPTIONS.iter().find(|s| s.kind == kind) {
                let mut provider = Provider::from_cli(preset);
                // A subscription connected before keeps the model chosen for it.
                if let Some(old) = app.chat.agents.providers.iter().find(|p| p.kind == kind) {
                    provider.model = old.model.clone();
                    if !old.models.is_empty() {
                        provider.models = old.models.clone();
                    }
                }
                app.chat.connect(provider);
                if kind == ApiKind::OpenCode {
                    app.chat.fetch_models(ctx);
                }
                app.chat.settings_open = false;
                app.chat.focus_composer = true;
            }
        }
        Some(Action::ConnectKey(i)) => app.chat.try_key(i, ctx),
        Some(Action::Use(i)) if i < app.chat.agents.providers.len() => {
            app.chat.agents.active = i;
            app.chat.push_provider();
        }
        Some(Action::UseModel(m)) => {
            if let Some(p) = app.chat.agents.active_mut() {
                p.model = m;
            }
            app.chat.push_provider();
        }
        Some(Action::UseModelReasoning(m, r)) => {
            if let Some(p) = app.chat.agents.active_mut() {
                p.model = m;
                p.reasoning = r;
            }
            app.chat.push_provider();
        }
        Some(Action::Remove(i)) if i < app.chat.agents.providers.len() => {
            app.chat.agents.providers.remove(i);
            let len = app.chat.agents.providers.len();
            // The active connection stays the same one; a row above it moves it up.
            if i < app.chat.agents.active {
                app.chat.agents.active -= 1;
            } else if app.chat.agents.active >= len {
                app.chat.agents.active = len.saturating_sub(1);
            }
            app.chat.push_provider();
        }
        Some(Action::Use(_) | Action::Remove(_) | Action::RemoveImage(_) | Action::Unqueue(_)) | None => {}
    }
}

/// The request entry `i` belongs to (the last one before it): its index, and whether it was sent
/// in Developer Mode ([`Entry::ReadOnly`] just before it).
fn request_before(entries: &[Entry], i: usize) -> Option<(usize, bool)> {
    let at = entries.get(..i)?.iter().rposition(|e| matches!(e, Entry::User(_)))?;
    Some((at, at > 0 && matches!(entries[at - 1], Entry::ReadOnly)))
}

/// Try again on the error at entry `i`: the request it failed, in that request's mode (read-only
/// if it was sent in Developer Mode, whatever the mode now), as it went when this run sent it (its
/// instructions and images), else its text.
pub(crate) fn retry(app: &mut FigApp, ctx: &egui::Context, i: usize) {
    let Some((at, read_only)) = request_before(&app.chat.entries, i) else { return };
    let Some(Entry::User(text)) = app.chat.entries.get(at) else { return };
    let text = text.clone();
    let conv = app.chat.conv();
    let sent = app.chat.last_sent.clone().filter(|r| r.at == at && r.conv == conv && r.text == text);
    app.chat.draft = text;
    app.chat.resend_read_only = read_only;
    app.chat.retry = sent;
    send(app, ctx);
}

/// Send `text` as a request that edits the selection in place (the tone dial's rewrite): one
/// version, whatever the Versions setting says, with the selection and its own undo as usual.
pub(crate) fn send_in_place(app: &mut FigApp, ctx: &egui::Context, text: String) {
    app.chat.draft = text;
    app.chat.one_version = true;
    send(app, ctx);
}

fn send(app: &mut FigApp, ctx: &egui::Context) {
    let in_place = std::mem::take(&mut app.chat.one_version);
    // A request queued or first sent in Developer Mode reads only even if the window left it.
    let resend_read_only = std::mem::take(&mut app.chat.resend_read_only);
    let text = app.chat.draft.trim().to_string();
    if text.is_empty() {
        return;
    }
    if app.chat.running {
        // Typed while the agent works: it goes when the turn is over.
        app.chat.queue.push((text, developer_mode(app) || resend_read_only));
        app.chat.draft.clear();
        app.chat.retry = None;
        return;
    }
    // Developer Mode as it is now in the window sending the turn decides the turn's tools, holds
    // for its calls to its end, and is the agent's live mode until that window changes it.
    app.chat.set_read_only(developer_mode(app));
    app.chat.turn_read_only = app.chat.read_only || resend_read_only;
    app.chat.live_read_only = app.chat.read_only;
    if app.chat.worker.is_none() && !app.chat.start_worker(ctx) {
        app.chat.retry = None;
        return;
    }
    let retry = app.chat.retry.take();
    let mut layers: Vec<LayerRef> = app.chat.selection.iter().map(|(l, _)| l.clone()).filter(|l| !app.chat.excluded.contains(&l.id)).collect();
    for (l, _) in std::mem::take(&mut app.chat.mentioned) {
        if !layers.iter().any(|x| x.id == l.id) {
            layers.push(l);
        }
    }
    // Try again repeats the request as it went: its instructions, skills and images, not what the
    // composer holds now.
    let in_place = retry.as_ref().map_or(in_place, |r| r.one_version);
    let (hidden, skill_names, image_names, images) = match retry {
        Some(r) => (r.hidden, r.skills, r.image_names, r.images),
        None => {
            let mut hidden = app.chat.hidden.take().unwrap_or_default();
            let skill_names = std::mem::take(&mut app.chat.picked_skills);
            for name in &skill_names {
                if let Some(sk) = app.chat.skills.iter().find(|s| &s.name == name) {
                    hidden.push_str(&format!("\n\n[Skill \"{}\": follow it for this request.]\n{}", sk.name, sk.body));
                }
            }
            let attachments = std::mem::take(&mut app.chat.images);
            let image_names: Vec<String> = attachments.iter().map(|a| a.name.clone()).collect();
            let images: Vec<figcraft_agent::neutral::Image> = attachments.into_iter().map(|a| a.image).collect();
            (hidden, skill_names, image_names, images)
        }
    };
    app.chat.last_sent = Some(SentRequest {
        text: text.clone(),
        hidden: hidden.clone(),
        skills: skill_names.clone(),
        image_names: image_names.clone(),
        images: images.clone(),
        one_version: in_place,
        // Set once its entry is in the conversation, below.
        at: 0,
        conv: app.chat.conv(),
    });
    // Developer Mode makes no versions: it changes nothing.
    let variants = if in_place || app.chat.turn_read_only { 1 } else { app.chat.agents.variants.clamp(1, 3) };
    let mut model_text = text.clone();
    if !hidden.trim().is_empty() {
        model_text.push_str("\n\n");
        model_text.push_str(hidden.trim());
    }
    if variants > 1 {
        model_text.push_str(&variant_instruction(variants));
    }
    let context = request_context(app, &layers, &model_text, &images);
    app.chat.draft.clear();
    app.chat.error = None;
    if !layers.is_empty() || !image_names.is_empty() || !skill_names.is_empty() {
        app.chat.entries.push(Entry::Refs { layers, images: image_names, skills: skill_names });
    }
    if app.chat.turn_read_only {
        app.chat.entries.push(Entry::ReadOnly);
    }
    app.chat.entries.push(Entry::User(text));
    if let Some(sent) = &mut app.chat.last_sent {
        sent.at = app.chat.entries.len() - 1;
    }
    app.chat.entries.push(Entry::Assistant(String::new()));
    app.chat.running = true;
    // The turn works in the window that sends it (its panel is drawing now), whichever has focus.
    app.chat.window = Some(app.windows.current);
    app.chat.begin_turn(&app.session);
    let read_only = app.chat.turn_read_only;
    let sent = app.chat.worker.as_ref().map(|w| {
        w.set_read_only(read_only);
        w.send_turn_as(model_text, context, images, read_only)
    });
    if let Some(Err(e)) = sent {
        app.chat.entries.push(Entry::Error(e));
        app.chat.running = false;
        app.chat.turn_failed = true;
    }
}

/// Everything a request carries besides the person's words: the skills, the design system and
/// documents, the pages and the layers' design context. The documents get what is left of the
/// smallest request a model takes after the rest, the person's `words` and the `images`.
pub(crate) fn request_context(app: &mut FigApp, layers: &[LayerRef], words: &str, images: &[figcraft_agent::neutral::Image]) -> Option<String> {
    let selection = selection_context(app, layers);
    let pages = pages_context(app);
    // A command-line agent gets the catalog with every request from craft-agent.
    let cli = app.chat.agents.active().is_some_and(|p| p.kind.is_cli());
    let skills = if cli { None } else { skills_catalog(&mut app.chat) };
    // An image the model reads counts whole against the request; one it can't read leaves a note.
    let vision = app.chat.agents.active().is_some_and(|p| p.vision);
    let asked = words.len() + if vision { images.iter().map(|i| i.data.len()).sum() } else { 100 };
    // Each part is followed by a blank line, and the context by one before the words.
    let used = asked + [&skills, &pages, &selection].into_iter().flatten().map(|s| s.len() + 2).sum::<usize>() + 4;
    let design = design_system(app, figcraft_agent::session::MIN_REQUEST.saturating_sub(used));
    let parts: Vec<String> = [skills, design, pages, selection].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// What the agent is told about the open document: the design context of the layers attached to
/// the request, or of the page when none are.
pub(crate) fn selection_context(app: &mut FigApp, layers: &[LayerRef]) -> Option<String> {
    let (params, intro) = if layers.is_empty() {
        (json!({"scope": "page", "depth": 1, "maxNodes": 30}), "No layers are attached: this is the current page.".to_string())
    } else {
        // A page stands for the frames on it.
        let doc = app.session.doc().ok()?;
        let mut ids: Vec<u64> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for l in layers {
            let id = figcraft_doc::NodeId(l.id);
            if doc.pages.contains(&id) {
                let kids = doc.node(id).map(|n| n.children.clone()).unwrap_or_default();
                names.push(format!("the page \"{}\" (id {}, {} top-level layers)", l.name, l.id, kids.len()));
                ids.extend(kids.iter().map(|k| k.0));
            } else {
                names.push(format!("\"{}\" (id {})", l.name, l.id));
                ids.push(l.id);
            }
        }
        if ids.is_empty() {
            return Some(format!("[Context from the open document. The user attached {}; it is empty.]", names.join(", ")));
        }
        (
            json!({"ids": ids, "depth": 1, "maxNodes": 30}),
            format!("The user attached these layers to the request: {}. Work on them unless the request says otherwise.", names.join(", ")),
        )
    };
    let value = app.session.execute("inspect.designContext", &params).ok()?;
    let text = serde_json::to_string(&value).ok()?;
    let text = figcraft_agent::neutral::clip(&text, 24_000);
    Some(format!(
        "[Context from the open document. {intro} Below is their `inspect.designContext`; coordinates are page units. Use the tools to read more.]\n{text}"
    ))
}

/// The canvas selection as the composer's chips. A new selection brings back any layer the
/// person took off the last one.
fn refresh_selection(app: &mut FigApp) {
    let ids = app.session.selection();
    let raw: Vec<u64> = ids.iter().map(|i| i.0).collect();
    if app.chat.selection.iter().map(|(l, _)| l.id).eq(raw.iter().copied()) {
        // Same layers: only their names may have changed.
        if let Ok(doc) = app.session.doc() {
            for (l, _) in &mut app.chat.selection {
                if let Some(n) = doc.node(figcraft_doc::NodeId(l.id)) {
                    l.name.clone_from(&n.name);
                }
            }
        }
        return;
    }
    app.chat.excluded.clear();
    app.chat.sel_kind = app.session.doc().map(|doc| selection_kind(doc, &ids)).unwrap_or_default();
    app.chat.selection = match app.session.doc() {
        Ok(doc) => ids
            .iter()
            .filter_map(|id| doc.node(*id).map(|n| (LayerRef { id: id.0, name: n.name.clone() }, crate::panels::layers::node_icon(doc, *id))))
            .collect(),
        Err(_) => Vec::new(),
    };
}

fn is_paste_key(e: &egui::Event) -> bool {
    matches!(e, egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.command && !modifiers.shift)
}

/// Attach the clipboard's image. `quiet`: a paste of text is no error.
fn paste_image(app: &mut FigApp, ctx: &egui::Context, quiet: bool) {
    match app.services.clipboard_get_png() {
        Some(bytes) => {
            let n = app.chat.images.len() + 1;
            app.chat.attach_png(ctx, trf("Pasted image {n}", &[("n", &n)]), &bytes);
        }
        None if !quiet => app.chat.error = Some(tr("The clipboard holds no image.").to_string()),
        None => {}
    }
}

/// One suggested request above the composer, one line, cut to fit; `true` when clicked.
fn ask_row(ui: &mut Ui, t: &Tokens, text: &str) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 20.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(4), Stroke::new(2.0, t.focus), egui::StrokeKind::Inside);
    }
    ui.painter().text(pos2(rect.min.x + 4.0, rect.center().y), egui::Align2::LEFT_CENTER, "↳", regular(10.5), t.text_tertiary);
    let shown = widgets::elide_font(ui, text, (w - 22.0).max(30.0), regular(10.5));
    let color = if resp.hovered() { t.text } else { t.text_secondary };
    ui.painter().text(pos2(rect.min.x + 18.0, rect.center().y), egui::Align2::LEFT_CENTER, shown, regular(10.5), color);
    a11y::named_button(&resp, text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(text).clicked()
}

/// Whether the @ the person closed is gone from the draft (so a new one opens the list again).
fn typed_closed_gone(draft: &str, closed: Option<usize>) -> bool {
    closed.is_some_and(|at| !matches!(draft.chars().nth(at), Some('@' | '/')))
}

/// The list an @ or a / opens (icon, name, what it is); the index clicked.
fn mention_list(ui: &mut Ui, t: &Tokens, rows: &[(icons::Icon, String, String)], pick: usize) -> Option<usize> {
    let mut picked = None;
    egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(3)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            for (i, (icon, name, kind)) in rows.iter().enumerate() {
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
                if i == pick || resp.hovered() {
                    ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
                }
                let icon_rect = egui::Rect::from_center_size(pos2(rect.min.x + 11.0, rect.center().y), vec2(12.0, 12.0));
                icons::paint(ui.painter(), icon_rect, *icon, t.icon_secondary);
                let name_w = (w - 24.0) * 0.55;
                let shown = widgets::elide_font(ui, name, name_w.max(30.0), regular(11.0));
                let used = ui.painter().layout_no_wrap(shown.clone(), regular(11.0), t.text).size().x;
                ui.painter().text(pos2(rect.min.x + 22.0, rect.center().y), egui::Align2::LEFT_CENTER, shown, regular(11.0), t.text);
                let kind_w = (w - 34.0 - used).max(20.0);
                let kind_shown = widgets::elide_font(ui, kind, kind_w, regular(10.0));
                ui.painter().text(pos2(rect.max.x - 6.0, rect.center().y), egui::Align2::RIGHT_CENTER, kind_shown, regular(10.0), t.text_tertiary);
                a11y::list_item(&resp, &format!("{name} ({kind})"), i == pick);
                if resp.clicked() {
                    picked = Some(i);
                }
            }
        },
    );
    picked
}

/// The file's pages and the frames on each, told once per conversation and again when they
/// changed, so the agent can find, open and add pages the way it uses components.
pub(crate) fn pages_context(app: &mut FigApp) -> Option<String> {
    use std::hash::{Hash, Hasher};
    const FRAMES: usize = 15;
    let doc = app.session.doc().ok()?;
    let current = app.session.page().ok();
    let mut text = String::from(
        "[The file's pages. Read one with design_context {ids: its frames}; open one with run_command page.select {id} (say so: the user sees the page in front); \
add one with page.add {name}; move frames with object.moveToPage {ids, page}. Put new work on the page it belongs to, or a new page, not on top of other work.]",
    );
    for p in &doc.pages {
        let Some(page) = doc.node(*p) else { continue };
        if doc.is_divider(*p) {
            continue;
        }
        let names: Vec<String> =
            page.children.iter().filter_map(|c| doc.node(*c)).take(FRAMES).map(|n| format!("\"{}\" {}", n.name, n.id.0)).collect();
        let more = page.children.len().saturating_sub(FRAMES);
        text.push_str(&format!(
            "\n- \"{}\" id {}{}: {}{}",
            page.name,
            p.0,
            if Some(*p) == current { " (in front)" } else { "" },
            if names.is_empty() { "empty".to_string() } else { names.join(", ") },
            if more > 0 { format!(" and {more} more") } else { String::new() }
        ));
    }
    if !doc.pages.iter().any(|p| doc.node(*p).is_some_and(|n| figcraft_agent::brief::is_page(&n.name))) {
        text.push_str(&format!("\nThis file has no '{}' page yet.", figcraft_agent::brief::PAGE));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let hash = h.finish();
    if app.chat.pages_sent == Some(hash) {
        return None;
    }
    app.chat.pages_sent = Some(hash);
    Some(text)
}

/// The skills the model can load, told once per conversation and again when they changed.
fn skills_catalog(chat: &mut Chat) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let text = figcraft_agent::skills::catalog(&chat.skills)?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let hash = h.finish();
    if chat.catalog_sent == Some(hash) {
        return None;
    }
    chat.catalog_sent = Some(hash);
    Some(text)
}

/// "12 s · 3.4k tokens": the line under an answer.
fn stats_line(secs: u64, tokens: u64) -> String {
    let time = if secs < 60 { trf("{n} s", &[("n", &secs)]) } else { trf("{m} min {s} s", &[("m", &(secs / 60)), ("s", &(secs % 60))]) };
    if tokens == 0 {
        return time;
    }
    let count = if tokens < 1000 { tokens.to_string() } else { format!("{:.1}k", tokens as f64 / 1000.0) };
    format!("{time} · {}", trf("{count} tokens", &[("count", &count)]))
}

/// What the model is told with "Rebuild as editable layers" (the person's bubble shows only the
/// short request).
const REBUILD_PROMPT: &str = "[Rebuild the attached screenshot as an editable design in this file.
- Make one new top-level frame the size of the screenshot, placed beside the existing content (not on top of it), named after the screen.
- Rebuild the structure with nested auto-layout frames (rows, columns, cards, lists), real text layers with the same copy, sizes and weights, and the same colours, radii, strokes and shadows. No image of the screenshot itself.
- Use the file's styles, variables and components when they fit.
- Give layers clear names. Use simple shapes for icons and images, sized like the original.
- When done, take a screenshot of the new frame, compare it with the original, and fix the differences.]";

/// The file's styles, variables, components and design-language documents, for the model to build
/// with, the documents within `room` bytes with the rest. `None` when the file has none, or when
/// this conversation was already told the same.
pub(crate) fn design_system(app: &mut FigApp, room: usize) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let styles = app.session.execute("style.list", &json!({})).ok().filter(|v| v.as_array().is_some_and(|a| !a.is_empty()));
    let variables = app.session.execute("variable.list", &json!({})).ok().filter(|v| {
        v.get("variables").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
            || v.get("collections").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
    });
    let components: Vec<String> = match app.session.doc() {
        Ok(doc) => {
            let pages: std::collections::HashSet<figcraft_doc::NodeId> = doc.pages.iter().copied().collect();
            doc.nodes()
                .filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Component { .. } | figcraft_doc::NodeKind::ComponentSet { .. }))
                // A variant is listed through its set.
                .filter(|n| !n.parent.and_then(|p| doc.node(p)).is_some_and(|p| matches!(p.kind, figcraft_doc::NodeKind::ComponentSet { .. })))
                .filter(|n| doc.page_of(n.id).is_some_and(|p| pages.contains(&p)))
                .take(80)
                .map(|n| {
                    let set = if matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }) { " (set of variants)" } else { "" };
                    format!("\"{}\" id {}{set}", n.name, n.id.0)
                })
                .collect()
        }
        Err(_) => Vec::new(),
    };
    let mut text = String::new();
    if styles.is_some() || variables.is_some() || !components.is_empty() {
        text.push_str(
            "[The file's design system. Build with it: colours as {$var: name} or fillStyle/strokeStyle, text with textStyle, \
shadows with effectStyle, existing components with instance.create. Add a raw value only when nothing fits, and say so.]",
        );
    }
    if let Some(v) = &styles {
        text.push_str("\nStyles: ");
        text.push_str(&figcraft_agent::neutral::clip(&v.to_string(), 8_000));
    }
    if let Some(v) = &variables {
        text.push_str("\nVariables: ");
        text.push_str(&figcraft_agent::neutral::clip(&v.to_string(), 8_000));
    }
    if !components.is_empty() {
        text.push_str("\nComponents: ");
        text.push_str(&components.join(", "));
    }
    let documents = app.session.doc().ok().and_then(|doc| figcraft_agent::documents::context(doc, room.saturating_sub(text.len() + 2)));
    if let Some(d) = documents {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&d);
    }
    if text.is_empty() {
        return None;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    // The text holds long documents shortened: an edit in what was left out is a change too.
    if let Ok(doc) = app.session.doc() {
        figcraft_agent::documents::list(doc).iter().for_each(|(_, md)| md.hash(&mut h));
    }
    let hash = h.finish();
    if app.chat.design_sent == Some(hash) {
        return None;
    }
    app.chat.design_sent = Some(hash);
    Some(text)
}

/// The `trigger` (@ or /) being typed before the cursor at char `cursor`, at the start of a word.
pub(crate) fn token_query(text: &str, cursor: usize, trigger: char) -> Option<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let mut i = cursor;
    while i > 0 {
        let c = chars[i - 1];
        if c == trigger {
            let at = i - 1;
            if at == 0 || chars[at - 1].is_whitespace() {
                return Some((at, chars[i..cursor].iter().collect()));
            }
            return None;
        }
        if c.is_whitespace() || cursor - i >= 40 {
            return None;
        }
        i -= 1;
    }
    None
}

/// The layers an @ query names, best first: components, pages, then frames, then the rest; a
/// name starting with the query before one containing it.
pub(crate) fn mention_candidates(doc: &figcraft_doc::Document, query: &str) -> Vec<MentionHit> {
    use figcraft_doc::NodeKind as K;
    const MAX: usize = 8;
    let q = query.to_lowercase();
    let pages: std::collections::HashSet<figcraft_doc::NodeId> = doc.pages.iter().copied().collect();
    let mut hits: Vec<(u8, bool, MentionHit)> = Vec::new();
    for n in doc.nodes() {
        let on_page = pages.contains(&n.id) || doc.page_of(n.id).is_some_and(|p| pages.contains(&p));
        if !on_page || n.name.trim().is_empty() {
            continue;
        }
        let name = n.name.to_lowercase();
        if !name.contains(&q) {
            continue;
        }
        let (rank, kind) = match n.kind {
            K::Component { .. } | K::ComponentSet { .. } => (0, crate::i18n::tr_noop("Component")),
            K::Page { .. } => (1, crate::i18n::tr_noop("Page")),
            K::Frame | K::Section { .. } => (2, crate::i18n::tr_noop("Frame")),
            K::Instance { .. } => (3, crate::i18n::tr_noop("Instance")),
            K::Text(_) => (4, crate::i18n::tr_noop("Text")),
            _ => (5, crate::i18n::tr_noop("Layer")),
        };
        // With nothing typed yet, only the things worth naming: components, pages, frames.
        if q.is_empty() && rank > 2 {
            continue;
        }
        let icon = if pages.contains(&n.id) { icons::Icon::Page } else { crate::panels::layers::node_icon(doc, n.id) };
        hits.push((rank, !name.starts_with(&q), MentionHit { layer: LayerRef { id: n.id.0, name: n.name.clone() }, icon, kind }));
    }
    hits.sort_by_key(|(rank, later, _)| (*later, *rank));
    hits.into_iter().take(MAX).map(|(_, _, h)| h).collect()
}

/// What the selection is, from its layers' kinds.
fn selection_kind(doc: &figcraft_doc::Document, ids: &[figcraft_doc::NodeId]) -> SelKind {
    use figcraft_doc::NodeKind as K;
    let kinds: Vec<&K> = ids.iter().filter_map(|id| doc.node(*id)).map(|n| &n.kind).collect();
    if kinds.is_empty() {
        SelKind::None
    } else if kinds.iter().all(|k| matches!(k, K::Text(_))) {
        SelKind::Text
    } else if kinds.iter().any(|k| matches!(k, K::Component { .. } | K::ComponentSet { .. })) {
        SelKind::Component
    } else if kinds.iter().all(|k| matches!(k, K::Instance { .. })) {
        SelKind::Instance
    } else if kinds.iter().all(|k| matches!(k, K::Frame | K::Section { .. } | K::Group)) {
        SelKind::Frame
    } else {
        SelKind::Other
    }
}

const TEXT_ASKS: &[&str] = &[
    crate::i18n::tr_noop("Rewrite the copy to be clearer and shorter"),
    crate::i18n::tr_noop("Translate the text to English"),
    crate::i18n::tr_noop("Fix the type hierarchy"),
];
const COMPONENT_ASKS: &[&str] = &[
    crate::i18n::tr_noop("Add hover, pressed and disabled variants"),
    crate::i18n::tr_noop("Check the selection for spacing and contrast problems"),
    crate::i18n::tr_noop("Write a description for this component"),
];
const INSTANCE_ASKS: &[&str] = &[crate::i18n::tr_noop("Fill this with realistic content"), crate::i18n::tr_noop("Make three variations of this")];
const FRAME_ASKS: &[&str] = &[
    crate::i18n::tr_noop("Tidy up the spacing and alignment"),
    crate::i18n::tr_noop("Make this responsive with auto layout"),
    crate::i18n::tr_noop("Make three variations of this"),
];
const OTHER_ASKS: &[&str] =
    &[crate::i18n::tr_noop("Turn this into a component with variants"), crate::i18n::tr_noop("Match the colours to the file's styles")];

/// The requests offered above the composer for what is selected.
fn selection_asks(kind: SelKind) -> &'static [&'static str] {
    match kind {
        SelKind::None => &[],
        SelKind::Text => TEXT_ASKS,
        SelKind::Component => COMPONENT_ASKS,
        SelKind::Instance => INSTANCE_ASKS,
        SelKind::Frame => FRAME_ASKS,
        SelKind::Other => OTHER_ASKS,
    }
}

/// The tone dial's steps along each axis, as the dial names them.
const TONE_FORMALITY: [&str; 5] = [
    crate::i18n::tr_noop("very formal"),
    crate::i18n::tr_noop("formal"),
    crate::i18n::tr_noop("neutral"),
    crate::i18n::tr_noop("casual"),
    crate::i18n::tr_noop("very casual"),
];
const TONE_LENGTH: [&str; 5] = [
    crate::i18n::tr_noop("very concise"),
    crate::i18n::tr_noop("concise"),
    crate::i18n::tr_noop("same length"),
    crate::i18n::tr_noop("expanded"),
    crate::i18n::tr_noop("very expanded"),
];
/// What each length step asks of the model.
const TONE_LENGTH_ASK: [&str; 5] = [
    crate::i18n::tr_noop("much shorter than it is now"),
    crate::i18n::tr_noop("shorter than it is now"),
    crate::i18n::tr_noop("about as long as it is now"),
    crate::i18n::tr_noop("longer than it is now"),
    crate::i18n::tr_noop("much longer than it is now"),
];

/// The step (0 to 4) a dial axis at `v` (-1 to 1) is on.
pub(crate) fn tone_step(v: f64) -> usize {
    if v.is_nan() {
        return 2;
    }
    // Inside -1..=1, so the rounded value is 0 to 4.
    ((v.clamp(-1.0, 1.0) + 1.0) * 2.0).round() as usize
}

/// The dial's position in words, as it shows and is announced: "Tone: casual, expanded".
pub(crate) fn tone_label(tone: [f64; 2]) -> String {
    trf("Tone: {formality}, {length}", &[("formality", &tr(TONE_FORMALITY[tone_step(tone[0])])), ("length", &tr(TONE_LENGTH[tone_step(tone[1])]))])
}

/// The rewrite request the dial sends for its position.
pub(crate) fn tone_prompt(tone: [f64; 2]) -> String {
    trf(
        "Rewrite the selected copy in a {formality} tone and make it {length}. Keep what it says, and edit the text layers in place.",
        &[("formality", &tr(TONE_FORMALITY[tone_step(tone[0])])), ("length", &tr(TONE_LENGTH_ASK[tone_step(tone[1])]))],
    )
}

/// The tone dial for selected text: a slider from formal to casual and one from concise to
/// expanded (the arrow keys move each one along its axis), the tone they make, and the button
/// that asks for the rewrite. Without a model it says so in place of the button.
pub(crate) fn tone_dial(ui: &mut Ui, t: &Tokens, tone: &mut [f64; 2], ready: bool) -> Option<Action> {
    let axes = [
        (tr("Formal"), tr("Casual"), tr("Formal to casual"), "agent-tone-formality"),
        (tr("Concise"), tr("Expanded"), tr("Concise to expanded"), "agent-tone-length"),
    ];
    let font = regular(10.0);
    let side = axes
        .iter()
        .flat_map(|(a, b, _, _)| [*a, *b])
        .map(|s| ui.painter().layout_no_wrap(s.to_string(), font.clone(), t.text).size().x)
        .fold(0.0_f32, f32::max)
        + 4.0;
    for (i, (start, end, name, key)) in axes.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let lead =
                ui.add_sized(vec2(side, 20.0), crate::controls::Caption::new(RichText::new(*start).font(font.clone()).color(t.text_secondary)));
            a11y::label(&lead, start);
            let w = (ui.available_width() - side - 4.0).max(40.0);
            let id = ui.scope_id().with(*key);
            if let Some((v, _)) = widgets::slider(ui, id, -1.0..=1.0, Some(0.0), Some(tone[i]), w, name) {
                // A double-click puts the axis back in the middle. A slider that was clicked takes
                // the keyboard, so the arrows go on from where the pointer put it; one that has it
                // keeps its arrow lock (asking again would drop it, and the next arrow would move
                // the keyboard away).
                tone[i] = v.unwrap_or(0.0).clamp(-1.0, 1.0);
                if !ui.memory(|m| m.has_focus(id)) {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
            let trail = ui.add_sized(vec2(side, 20.0), crate::controls::Caption::new(RichText::new(*end).font(font.clone()).color(t.text_secondary)));
            a11y::label(&trail, end);
        });
    }
    let label = tone_label(*tone);
    let mut picked = None;
    if ready {
        let resp = ui.caption(RichText::new(&label).font(regular(10.0)).color(t.text_secondary));
        a11y::announce(&resp, &label);
        let ask = tr("Rewrite in this tone");
        if ask_row(ui, t, ask) {
            picked = Some(Action::SendInPlace(tone_prompt(*tone)));
        }
    } else {
        let why = trf("{tone}. Connect a model to rewrite the text in this tone.", &[("tone", &label)]);
        let resp = ui.caption(RichText::new(&why).font(regular(10.0)).color(t.text_secondary));
        a11y::announce(&resp, &why);
        let connect = tr("Connect a model…");
        if ask_row(ui, t, connect) {
            picked = Some(Action::OpenSettings);
        }
    }
    picked
}

/// Undo (or redo) the canvas changes of the answer at entry `i`, all its steps at once.
pub(crate) fn undo_changes(app: &mut FigApp, i: usize, undo: bool) {
    app.chat.finish_turn(&app.session);
    // The window's mode now, not as the panel last drew it: Developer Mode changes nothing.
    app.chat.set_read_only(developer_mode(app));
    if !(if undo { app.chat.can_undo(i) } else { app.chat.can_redo(i) }) {
        return;
    }
    let Some(Entry::Changes { steps, .. }) = app.chat.entries.get(i) else { return };
    let steps = *steps;
    let id = if undo { "edit.undo" } else { "edit.redo" };
    // The answer's steps may be on several pages: take them all back, wherever they were made.
    for _ in 0..steps {
        app.run(id, json!({"scope": "file"}));
    }
    let depth = app.session.undo_depth().0;
    app.chat.answer_doc = doc_of(&app.session, app.chat.document).map(|d| (i, d));
    if let Some(Entry::Changes { undone, depth: d, .. }) = app.chat.entries.get_mut(i) {
        *undone = undo;
        if !undo {
            *d = depth;
        }
    }
    app.chat.save_entries();
}

/// Select the layers an answer or a step changed (those still in the file, on the page of the
/// first) and zoom to them.
fn show_layers(app: &mut FigApp, ids: &[u64]) {
    let Ok(doc) = app.session.doc() else { return };
    let present: Vec<u64> = ids.iter().copied().filter(|id| doc.contains(figcraft_doc::NodeId(*id))).collect();
    let page = present.first().and_then(|id| doc.page_of(figcraft_doc::NodeId(*id)));
    let on_page: Vec<u64> = present.into_iter().filter(|id| doc.page_of(figcraft_doc::NodeId(*id)) == page).collect();
    if on_page.is_empty() {
        app.chat.error = Some(tr("Those layers are no longer in this file.").to_string());
        return;
    }
    app.run("select.set", json!({"ids": on_page}));
    app.run("view.zoomSelection", json!({}));
}

/// The window is in Developer Mode (the Inspect tab): the agent only reads.
pub(crate) fn developer_mode(app: &FigApp) -> bool {
    app.ui.right_tab == crate::RightTab::Inspect
}

/// The parameter an in-app agent request carries: `true` when its turn was sent in Developer Mode.
pub(crate) const READ_ONLY_MARK: &str = "agentReadOnly";

/// Check an in-app agent request in the window about to run it, whose mode may differ from the one
/// it was queued in: a call that isn't a read is refused when its turn was sent in Developer Mode
/// or this window is in it now. Returns the request's parameters without the mark.
pub(crate) fn refuse_in_developer_mode(app: &FigApp, method: &str, p: &Value) -> Result<Option<Value>, String> {
    let Some(turn) = p.get(READ_ONLY_MARK) else { return Ok(None) };
    let mut params = p.clone();
    if let Some(o) = params.as_object_mut() {
        o.remove(READ_ONLY_MARK);
    }
    if (turn.as_bool() != Some(false) || developer_mode(app)) && !figcraft_agent::readonly::dispatch_allows(method, &params) {
        return Err("Developer Mode only inspects: switch to Design (Shift+D) to edit".into());
    }
    Ok(Some(params))
}

/// One file an offered list stands for: the layer, its token (a layer remade under the same id,
/// as undo can, is another layer), the file name and the export setting.
pub(crate) type OfferedJob = (u64, figcraft_doc::NodeGuid, String, figcraft_doc::ExportSetting);

/// An offered list (sorted by id) and the files it stands for.
type Offered = (Vec<figcraft_agent::readonly::OfferedAsset>, Vec<OfferedJob>);

/// What exporting the assets of `ids` (in [`offer_ids`] order) in open file `uid` writes now, in
/// the card's terms. `None` when that file isn't open.
fn offered_now(app: &FigApp, uid: u64, ids: &[u64]) -> Option<Offered> {
    let doc = &app.session.docs.iter().find(|d| d.uid == uid)?.doc;
    let ids: Vec<figcraft_doc::NodeId> = ids.iter().map(|id| figcraft_doc::NodeId(*id)).collect();
    let mut assets: Vec<figcraft_agent::readonly::OfferedAsset> =
        serde_json::to_value(figcraft_engine::devinspect::assets(doc, &ids)).ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
    assets.sort_by_key(|a| a.id);
    let guid = |id| doc.node(id).map_or(figcraft_doc::NodeGuid::ZERO, |n| n.guid);
    let jobs = figcraft_engine::devinspect::asset_jobs(doc, &ids).into_iter().map(|j| (j.id.0, guid(j.id), j.file, j.setting)).collect();
    Some((assets, jobs))
}

/// Tie each new offer to the files it stands for, as it is first shown: Export writes those or
/// nothing. Runs each frame after the agent's events.
pub(crate) fn bind_offers(app: &mut FigApp) {
    for i in 0..app.chat.entries.len() {
        let Some(Entry::Exports { document: Some(uid), jobs: None, roots, .. }) = app.chat.entries.get(i) else { continue };
        let Some((listed, files)) = offered_now(app, *uid, roots) else { continue };
        if let Some(Entry::Exports { assets, jobs, .. }) = app.chat.entries.get_mut(i) {
            let mut shown = assets.clone();
            shown.sort_by_key(|a| a.id);
            // Changed between the agent's look and now: the card shows the list its files make.
            if shown != listed {
                *assets = listed;
            }
            *jobs = Some(files);
        }
    }
}

/// The offer at entry `i` from file `uid` no longer matches it: show the list as it is now, to be
/// confirmed again, and say why nothing was written.
fn reoffer(app: &mut FigApp, i: usize, uid: u64, now: Option<Offered>) {
    let Some((listed, files)) = now.filter(|(listed, _)| !listed.is_empty()) else {
        export_notice(app, tr("Those layers are no longer in this file."));
        // The card offers nothing to export any more.
        if let Some(Entry::Exports { assets, document: Some(d), jobs, .. }) = app.chat.entries.get_mut(i)
            && *d == uid
        {
            assets.clear();
            *jobs = Some(Vec::new());
        }
        return;
    };
    export_notice(app, tr("The assets changed since this list was made: check it and click Export again."));
    if let Some(Entry::Exports { assets, document: Some(d), jobs, .. }) = app.chat.entries.get_mut(i)
        && *d == uid
    {
        *assets = listed;
        *jobs = Some(files);
    }
}

/// Export the assets the agent offered at entry `i`, as the Inspect tab's Export all does: one
/// file through a save dialog, several into a folder the person picks.
///
/// It writes exactly the files the card stood for when the person saw it (each layer, file name
/// and setting), from the file the list was made from, or nothing: in another file, or for a list
/// read back from an earlier session, it refuses; when the files changed since (an asset added
/// under a listed frame, one gone, a new suffix or format), also while the folder picker was open,
/// the card shows the list as it is now to be confirmed again.
pub(crate) fn export_offered(app: &mut FigApp, i: usize) {
    let Some(Entry::Exports { assets, document, jobs, roots }) = app.chat.entries.get(i) else { return };
    let Some(uid) = *document else {
        export_notice(app, tr("This list is from an earlier session: ask again to export these assets."));
        return;
    };
    if app.session.ds().ok().map(|d| d.uid) != Some(uid) {
        export_notice(app, tr("Open the file this list came from to export it."));
        return;
    }
    let roots = roots.clone();
    let ids = live_roots(app, uid, &roots);
    let mut shown = assets.clone();
    shown.sort_by_key(|a| a.id);
    let confirmed = jobs.clone();
    let now = offered_now(app, uid, &ids);
    let Some(files) = confirmed.filter(|files| now.as_ref().is_some_and(|(listed, now)| *listed == shown && now == files)) else {
        reoffer(app, i, uid, now);
        return;
    };
    match files.as_slice() {
        [] => {}
        [(id, _, file, setting)] => {
            let (id, setting, name) = (figcraft_doc::NodeId(*id), setting.clone(), suggested_name(file).to_string());
            crate::export_panel::save_one_if(app, &[id], &setting, &name, move |app| still_confirmed(app, i, uid, &roots, &files).is_some());
        }
        _ => {
            let params = json!({"ids": ids, "assets": true});
            // The roots are found again once the folder is picked: one deleted meanwhile is left out.
            crate::export_panel::export_files_if(app, params, move |app, params| {
                let Some(live) = still_confirmed(app, i, uid, &roots, &files) else { return false };
                params["ids"] = json!(live);
                true
            });
        }
    }
}

/// The layers an offer is made of, in the one order its files are worked out in (by id): kept as
/// the card's roots, so the card, a refresh and the export number repeated names (" 2") alike.
fn offer_ids(mut ids: Vec<u64>) -> Vec<u64> {
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The name a one-file export suggests in its save dialog: the file's own name (a layer's
/// folders apply to folders).
fn suggested_name(file: &str) -> &str {
    file.rsplit('/').next().unwrap_or(file)
}

/// After the save dialog or folder picker: the offer at entry `i` still stands for `files` in file
/// `uid`, and that file is in front: the one the person has in front, not the one the dialog put
/// there to finish ([`FigApp::dialog_front`]). Otherwise nothing is written, and the card shows
/// what it is now, to be confirmed again. The card's `roots` still in the file when it holds.
fn still_confirmed(app: &mut FigApp, i: usize, uid: u64, roots: &[u64], files: &[OfferedJob]) -> Option<Vec<u64>> {
    let ids = live_roots(app, uid, roots);
    let now = offered_now(app, uid, &ids);
    if app.dialog_front.or_else(|| app.session.ds().ok().map(|d| d.uid)) != Some(uid) {
        export_notice(app, tr("Open the file this list came from to export it."));
        None
    } else if now.as_ref().is_some_and(|(_, now)| now == files) {
        // Written as confirmed: an earlier "check it and click Export again" no longer applies,
        // while another message shown since (an attachment's) stays.
        if app.chat.error.is_some() && app.chat.error == app.chat.export_notice {
            app.chat.error = None;
        }
        app.chat.export_notice = None;
        Some(ids)
    } else {
        reoffer(app, i, uid, now);
        None
    }
}

/// Say why an offered export wrote nothing, remembered as the export's own message, so a later
/// confirmed export clears it and nothing else.
fn export_notice(app: &mut FigApp, text: &str) {
    app.chat.error = Some(text.to_string());
    app.chat.export_notice = Some(text.to_string());
}

/// The card's `roots` still in open file `uid`: the export command refuses a missing id, and a
/// deleted root adds no files, so the card, the export and its last check all walk these.
fn live_roots(app: &FigApp, uid: u64, roots: &[u64]) -> Vec<u64> {
    let doc = app.session.docs.iter().find(|d| d.uid == uid).map(|d| &d.doc);
    roots.iter().copied().filter(|id| doc.is_some_and(|d| d.contains(figcraft_doc::NodeId(*id)))).collect()
}

/// Attach a render of the selected layers.
fn attach_render(app: &mut FigApp, ctx: &egui::Context) {
    let ids: Vec<u64> = app.chat.selection.iter().map(|(l, _)| l.id).filter(|id| !app.chat.excluded.contains(id)).collect();
    if ids.is_empty() {
        return;
    }
    let name = app.chat.selection.iter().find(|(l, _)| ids.contains(&l.id)).map(|(l, _)| l.name.clone()).unwrap_or_default();
    let rendered = app.session.execute("file.export", &json!({"format": "png", "scale": 1.0, "ids": ids})).map_err(|e| e.to_string()).and_then(|v| {
        use base64::Engine as _;
        let d = v.get("data").and_then(Value::as_str).ok_or_else(|| "the export returned no image".to_string())?;
        let d = d.split_once(',').map_or(d, |(_, b)| b);
        base64::engine::general_purpose::STANDARD.decode(d.trim()).map_err(|e| e.to_string())
    });
    match rendered {
        Ok(bytes) => app.chat.attach_png(ctx, name, &bytes),
        Err(e) => app.chat.error = Some(trf("Can't render the selection: {error}", &[("error", &e)])),
    }
}

/// Images dropped on the Agent panel are attached instead of placed on the canvas.
fn take_dropped_images(app: &mut FigApp, ctx: &egui::Context, panel: egui::Rect) {
    let over = ctx.input(|i| i.pointer.latest_pos().or(i.pointer.hover_pos())).is_some_and(|p| panel.contains(p));
    if !over || ctx.input(|i| i.raw.dropped_files.is_empty()) {
        return;
    }
    let image_ext = |p: &Path| {
        p.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
    };
    let dropped = ctx.input_mut(|i| {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut i.raw.dropped_files).into_iter().partition(|f| image_ext(f.path()));
        i.raw.dropped_files = rest;
        mine
    });
    for f in dropped {
        let name = f.path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tr("Dropped image").to_string());
        match figcraft_engine::file_access::read_capped(f.path(), crate::MAX_CLIPBOARD_PNG_BYTES as u64) {
            Ok(b) => app.chat.attach_png(ctx, name, &b),
            Err(_) if crate::services::hidden_by_sandbox(f.path(), crate::services::in_flatpak()) => {
                app.chat.error = Some(crate::services::sandbox_unreadable(&name));
            }
            Err(e) => app.chat.error = Some(trf("Can't read {name}: {error}", &[("name", &name), ("error", &e)])),
        }
    }
}

/// Open the Agent tab with the selection attached and the composer ready; with `prompt`, send it
/// (or queue it behind a running request). The canvas's context menu and ⌘⇧M come here.
pub fn ask(app: &mut FigApp, prompt: Option<&str>) {
    let ctx = app.ui_context.clone();
    let path = app.services.agent_config_path();
    app.chat.ensure_loaded(path);
    app.ui.versions = Default::default();
    app.ui.left_tab = crate::LeftTab::Agent;
    app.ui.open_left_panel();
    app.chat.remember_tab(true);
    app.chat.settings_open = false;
    app.chat.excluded.clear();
    refresh_selection(app);
    let Some(prompt) = prompt else { return };
    if !app.chat.ready() {
        app.chat.draft = prompt.to_string();
        return;
    }
    app.chat.draft = prompt.to_string();
    if let Some(ctx) = ctx {
        app.chat.sync_document(document_key(app));
        send(app, &ctx);
    }
}

/// Requests the canvas's context menu offers for the selection.
const QUICK_ASKS: &[&str] = &[
    crate::i18n::tr_noop("Tidy up the spacing and alignment"),
    crate::i18n::tr_noop("Turn this into a component with variants"),
    crate::i18n::tr_noop("Make three variations of this"),
    crate::i18n::tr_noop("Check contrast and accessibility, then fix what fails"),
];

/// The context menu's Agent entries for a selection; `true` when one was picked. `ids` are the
/// layers the menu was opened on (a row of the layers panel opens it on that row alone).
pub(crate) fn context_menu(app: &mut FigApp, ui: &mut Ui, t: &Tokens, ids: &[figcraft_doc::NodeId]) -> bool {
    let mut picked: Option<Option<&str>> = None;
    let key = if cfg!(target_os = "macos") { "⌘⇧M" } else { "Ctrl+Shift+M" };
    if crate::menus::item(ui, tr("Ask agent…"), key, true, false, t) {
        picked = Some(None);
    }
    let quick = crate::menus::submenu(ui, "agent-quick", tr("Agent quick actions"), t, |ui| {
        let mut out = None;
        for q in QUICK_ASKS {
            if crate::menus::item(ui, tr(q), "", true, false, t) {
                out = Some(tr(q));
            }
        }
        out
    });
    if let Some(q) = quick {
        picked = Some(Some(q));
    }
    let rename = crate::menus::item(ui, &crate::i18n::command(RENAME_COMMAND, "Rename layers"), "", true, false, t);
    crate::menus::separator(ui);
    if rename {
        if !crate::menus::dev_mode_refuses(app, RENAME_COMMAND) {
            let ids: Vec<u64> = ids.iter().map(|i| i.0).collect();
            app.run(RENAME_COMMAND, json!({"ids": ids}));
        }
        return true;
    }
    match picked {
        Some(prompt) => {
            let prompt = prompt.map(str::to_string);
            ask(app, prompt.as_deref());
            true
        }
        None => false,
    }
}

/// The command that renames layers from their content.
const RENAME_COMMAND: &str = "object.renameFromContent";
/// The Agent tab's ask for it.
const RENAME_ASK: &str = crate::i18n::tr_noop("Rename the layers from their content");

/// The command that draws a description as an editable icon or vector.
const VECTOR_COMMAND: &str = "vector.generate";
/// The composer's button for it, under a typed description.
const VECTOR_ASK: &str = crate::i18n::tr_noop("Make an editable icon");
/// The empty conversation's suggestion for it.
const VECTOR_SUGGESTION: &str = crate::i18n::tr_noop("Draw a settings gear icon with rounded strokes");

/// `vector.generate` from a menu or the Actions palette, which give no description: open the Agent
/// tab for one, typed in the composer and drawn with its Make an editable icon button.
pub fn describe_vector(app: &mut FigApp) {
    ask(app, None);
    if app.chat.ready() {
        app.toast(tr("Describe the icon or vector, then choose Make an editable icon."));
    } else {
        app.toast(tr("Connect an AI model in the Agent tab to generate vectors."));
    }
}

/// Each frame: finish a rename or place a drawing the model has answered, tell the engine whether a
/// drawing is still on its way (`vector.generate`), then whether a model can
/// take a rename (`object.renameFromContent`): none connected, one that can't be asked without its
/// own tools, free, or busy with one already.
pub fn publish_model(app: &mut FigApp) {
    use figcraft_engine::agent::AgentModel;
    crate::rename_layers::poll(app);
    crate::generate_vector::poll(app);
    app.session.vector_generating = app.chat.vector_job.is_some();
    app.session.agent_model = if !app.chat.ready() {
        AgentModel::None
    } else if app.chat.agents.active().is_some_and(|p| !figcraft_agent::answers_without_tools(p.kind)) {
        AgentModel::ToolsOnly
    } else if app.chat.rename_job.is_some() {
        AgentModel::Busy
    } else {
        AgentModel::Ready
    };
}

/// ⌘⇧M (Ctrl+Shift+M): open the Agent tab with the selection attached.
pub fn shortcut(app: &mut FigApp, ctx: &egui::Context) {
    let pressed =
        ctx.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::M)));
    if pressed {
        ask(app, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::Role;

    #[test]
    fn connection_check_spinners_expose_progress_indicators_with_labels() {
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        // Exercise both spinners in `connections_body`:
        // 1. Subscription status `None` (checking installed CLI programs)
        // 2. Local preset without a key while `trial` is in progress
        let local_preset = PRESETS.iter().position(|p| !p.needs_key()).expect("local preset without key");
        let (_tx_cli, rx_cli) = std::sync::mpsc::channel();
        let (_tx_trial, rx_trial) = std::sync::mpsc::channel();
        app.chat.cli_check = Some(rx_cli);
        app.chat.trial = Some((local_preset, rx_trial));

        let mut tree = None;
        for _ in 0..3 {
            app.before_input(&ctx);
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(400.0, 1200.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let t = Tokens::get(ui.ctx());
                let mut action = None;
                app.chat.connections_body(ui, &t, &mut action, true);
            });
            out.textures_delta.clear();
            tree = out.platform_output.accesskit_update;
        }
        let tree = tree.expect("AccessKit tree");
        let indicators: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::ProgressIndicator && n.label() == Some("Checking…")).collect();
        // Every subscription card (while `cli` is empty) plus the active local preset trial exposes a labelled progress indicator.
        assert!(
            indicators.len() > SUBSCRIPTIONS.len(),
            "expected labelled progress indicators for all subscription checks and the active preset check, got {}",
            indicators.len()
        );
    }

    fn tree_order_nodes(tree: &egui::accesskit::TreeUpdate) -> Vec<(egui::accesskit::NodeId, &egui::accesskit::Node)> {
        let map: std::collections::HashMap<_, _> = tree.nodes.iter().map(|(id, node)| (*id, node)).collect();
        let mut out = Vec::with_capacity(tree.nodes.len());
        fn walk<'a>(
            id: egui::accesskit::NodeId,
            map: &std::collections::HashMap<egui::accesskit::NodeId, &'a egui::accesskit::Node>,
            out: &mut Vec<(egui::accesskit::NodeId, &'a egui::accesskit::Node)>,
        ) {
            if let Some(&node) = map.get(&id) {
                out.push((id, node));
                for &child in node.children() {
                    walk(child, map, out);
                }
            }
        }
        if let Some(root) = tree.tree.as_ref().map(|t| t.root) {
            walk(root, &map, &mut out);
        }
        out
    }

    #[test]
    fn long_chat_tabs_from_first_to_last_copy_button_and_exposes_offscreen_text() {
        use egui::accesskit::{Action as AkAction, ActionRequest, Role as AkRole, TreeId};

        let turns = 18;
        let (mut h, _) = crate::live_tests::Harness::new();
        h.ctx.enable_accesskit();
        h.app.ui.left_tab = crate::LeftTab::Agent;
        h.app.ui.left_collapsed = false;
        // Let the panel sync its document key once before populating the synthetic conversation.
        h.frames(1);
        for i in 0..turns {
            h.app.chat.entries.push(Entry::User(format!("User request number {i} with enough detail to scroll the panel.")));
            h.app.chat.entries.push(Entry::Assistant(format!(
                "Assistant answer number {i}: line one of the reply explaining the design layout cleanly.\nSecond line of answer {i}."
            )));
            h.app.chat.entries.push(Entry::Stats { secs: i as u64 + 1, tokens: 100 + i as u64 });
        }
        // Wait for the conversation to settle before reading its controls.
        h.frames(5);
        let out = h.frame_output(vec![]);
        let shapes = crate::live_tests::flat(&out.shapes);
        let tree = out.platform_output.accesskit_update.expect("AccessKit tree");

        // Offscreen messages (not painted in the visible viewport) must remain discoverable in AccessKit.
        let labels: Vec<String> = tree.nodes.iter().filter_map(|(_, n)| n.value().or(n.label()).map(str::to_owned)).collect();
        let mut saw_unpainted_probe = false;
        for probe in ["User request number 2", "Assistant answer number 5", "User request number 8", "Assistant answer number 14"] {
            assert!(labels.iter().any(|l| l.contains(probe)), "chat text {probe:?} must be discoverable in AccessKit");
            if !crate::live_tests::has_text(&shapes, probe) {
                saw_unpainted_probe = true;
            }
        }
        assert!(saw_unpainted_probe, "at least one probed message must be scrolled outside the viewport");

        // Find the first focusable Copy button in tree order (avoiding clipped accessibility bounds).
        let ordered = tree_order_nodes(&tree);
        let first_copy_id = ordered
            .iter()
            .find_map(|(id, n)| (n.role() == AkRole::Button && n.label() == Some("Copy") && n.supports_action(AkAction::Focus)).then_some(*id))
            .expect("first focusable Copy button");

        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Focus,
            target_tree: TreeId::ROOT,
            target_node: first_copy_id,
            data: None,
        })]);
        h.skip(0.5);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        assert_eq!(tree.focus, first_copy_id, "first Copy button must hold focus");

        let tab = |shift: bool| {
            let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
            vec![
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers },
            ]
        };

        // Tab forward from the first Copy button until focus leaves the chat controls, counting distinct Copy buttons.
        let mut seen_forward = vec![first_copy_id];
        for _ in 0..(turns * 3) {
            h.frame(tab(false));
            h.skip(0.15);
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            let focused_node = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n);
            let label = focused_node.and_then(|n| n.label());
            if label == Some("Copy") {
                if seen_forward.last().copied() != Some(tree.focus) {
                    seen_forward.push(tree.focus);
                }
            } else if label != Some("Edit") {
                break;
            }
        }
        assert_eq!(seen_forward.len(), turns, "Tab must reach every single Copy button from first to last");
        let last_copy_id = *seen_forward.last().unwrap();

        // Focus the last Copy button and Shift+Tab back until reaching the first Copy button.
        h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
            action: AkAction::Focus,
            target_tree: TreeId::ROOT,
            target_node: last_copy_id,
            data: None,
        })]);
        h.skip(0.5);
        let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        assert_eq!(tree.focus, last_copy_id, "last Copy button must hold focus");

        let mut seen_backward = vec![last_copy_id];
        for _ in 0..(turns * 3) {
            h.frame(tab(true));
            h.skip(0.15);
            let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
            let focused_node = tree.nodes.iter().find(|(id, _)| *id == tree.focus).map(|(_, n)| n);
            let label = focused_node.and_then(|n| n.label());
            if label == Some("Copy") {
                if seen_backward.last().copied() != Some(tree.focus) {
                    seen_backward.push(tree.focus);
                }
                if tree.focus == first_copy_id {
                    break;
                }
            } else if label != Some("Edit") {
                break;
            }
        }
        seen_backward.reverse();
        assert_eq!(seen_backward, seen_forward, "Shift+Tab must revisit every Copy button in reverse order");
    }

    #[test]
    fn cached_chat_without_accesskit_tabs_past_empty_exports_and_disabled_changes_both_ways() {
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, Tokens::light());
        let filler = (0..36).map(|n| format!("Intervening explanation line {n} spanning the chat column.")).collect::<Vec<_>>().join("\n");
        app.chat.entries = vec![
            Entry::User("First request".into()),
            Entry::Assistant("First reply".into()),
            Entry::Exports { assets: Vec::new(), document: Some(1), jobs: Some(Vec::new()), roots: Vec::new() },
            Entry::Changes { layers: Vec::new(), steps: 2, depth: 1, undone: false, live: false },
            Entry::Note(filler),
        ];
        let followups = 8;
        for i in 0..followups {
            app.chat.entries.push(Entry::User(format!("Follow-up request {i}.")));
            app.chat.entries.push(Entry::Assistant(format!("Follow-up answer {i}.")));
        }
        let mut frame = |events| chat_frame(&mut app, &ctx, 280.0, None, events).0;
        let _ = frame(vec![]);
        let out = frame(vec![]);
        assert!(out.platform_output.accesskit_update.is_none());
        let (from, to) = visible_text_span(&out, "Copy").expect("first visible Copy");
        let center = from + (to - from) * 0.5;
        let candidates: Vec<_> = ctx.memory(|m| m.focus_candidates().iter().map(|c| c.id).collect());
        let first = candidates
            .iter()
            .filter_map(|&id| ctx.read_response(id).filter(|r| r.rect.contains(center)).map(|r| (r.rect.area(), id)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("first Copy focus candidate")
            .1;
        ctx.memory_mut(|m| m.request_focus(first));
        let _ = frame(vec![]);
        assert_eq!(a11y::focused_name(&ctx), "Copy");
        let mut next_copy = |modifiers| {
            for _ in 0..2 {
                let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers };
                let _ = frame(vec![tab(true), tab(false)]);
                let _ = frame(vec![]);
                match a11y::focused_name(&ctx).as_str() {
                    "Copy" => return ctx.memory(|m| m.focused()).expect("focused Copy"),
                    "Edit" => continue,
                    name => panic!("unexpected focus: {name}"),
                }
            }
            panic!("Tab did not reach the next Copy button");
        };
        let mut forward = vec![first];
        for _ in 0..followups {
            let id = next_copy(egui::Modifiers::NONE);
            assert!(!forward.contains(&id));
            forward.push(id);
        }
        assert!(forward.iter().any(|id| !candidates.contains(id)), "Tab must reach controls omitted from the first cached frame");
        for &id in forward.iter().rev().skip(1) {
            assert_eq!(next_copy(egui::Modifiers::SHIFT), id);
        }
    }

    fn chat_frame(
        app: &mut FigApp,
        ctx: &egui::Context,
        height: f32,
        offset: Option<f32>,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Action>) {
        app.before_input(ctx);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, height))),
            time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
            events,
            ..Default::default()
        };
        let mut action = None;
        let mut out = ctx.run_ui(input, |ui| {
            let mut list = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if let Some(y) = offset {
                list = list.vertical_scroll_offset(y);
            }
            list.show(ui, |ui| {
                ui.set_width(280.0);
                let t = Tokens::get(ui.ctx());
                app.chat.messages(ui, &t, &mut action);
            });
        });
        out.textures_delta.clear();
        (out, action)
    }

    fn visible_text_span(out: &egui::FullOutput, text: &str) -> Option<(egui::Pos2, egui::Pos2)> {
        fn find(shape: &egui::Shape, clip: egui::Rect, text: &str) -> Option<(egui::Pos2, egui::Pos2)> {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, clip, text)),
                egui::Shape::Text(t) => {
                    let value = t.galley.text();
                    let start = value[..value.find(text)?].chars().count();
                    let at = |i| t.pos + t.galley.pos_from_cursor(egui::text::CCursor::new(i)).center().to_vec2();
                    let (from, to) = (at(start), at(start + text.chars().count()));
                    (clip.contains(from) && clip.contains(to)).then_some((from, to))
                }
                _ => None,
            }
        }
        out.shapes.iter().find_map(|s| find(&s.shape, s.clip_rect, text))
    }

    #[test]
    fn dragging_a_selection_in_long_code_does_not_scroll_chat() {
        use egui::{Event, Modifiers, PointerButton};

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, Tokens::light());
        let code = (0..60).map(|i| format!("let line_{i:03} = {i};")).collect::<Vec<_>>().join("\n");
        app.chat.entries.push(Entry::User("Show me a long snippet".into()));
        app.chat.entries.push(Entry::Assistant(format!("Here is the snippet:\n```rust\n{code}\n```")));
        for i in 0..8 {
            app.chat.entries.push(Entry::Assistant(format!("Trailing reply {i}.")));
        }
        let mut frame = |events| chat_frame(&mut app, &ctx, 280.0, None, events).0;
        let part = "line_002";
        let points = |out: &egui::FullOutput| visible_text_span(out, part).expect("both ends of the code selection are visible");
        let _ = frame(vec![]);
        let (from, to) = points(&frame(vec![]));
        assert!(to.x - from.x > 10.0);
        let stationary = |out: &egui::FullOutput| {
            let (start, end) = points(out);
            assert!(start.distance(from) < 0.5 && end.distance(to) < 0.5, "the visible code must stay under the pointer");
        };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let _ = frame(vec![Event::PointerMoved(from)]);
        stationary(&frame(vec![button(from, true)]));
        stationary(&frame(vec![Event::PointerMoved(to)]));
        for _ in 0..12 {
            stationary(&frame(vec![]));
        }
        stationary(&frame(vec![button(to, false)]));
        let out = frame(vec![Event::Copy]);
        stationary(&out);
        assert!(out.platform_output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(s) if s == part)));
    }

    fn accesskit_button<'a>(tree: &'a egui::accesskit::TreeUpdate, label: &str) -> &'a (egui::accesskit::NodeId, egui::accesskit::Node) {
        tree.nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(label))
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    fn assert_chat_a11y_tree(tree: &egui::accesskit::TreeUpdate, group: &str, toggle: egui::accesskit::NodeId, export: egui::accesskit::NodeId) {
        use egui::accesskit::{Action as AkAction, Role as AkRole};

        let labels: Vec<_> =
            tree.nodes.iter().filter(|(_, n)| n.role() == AkRole::Label).flat_map(|(_, n)| [n.label(), n.value()].into_iter().flatten()).collect();
        for probe in [
            "Created header frame 1200x64",
            "Attached image mockup.png",
            "Layout summary",
            "Updated Header with 24px padding",
            ".header { padding: 24px; }",
            "Changed 1 layer",
            "Ready to export",
            "App Icon · PNG 2x",
            "Nothing is written until you export.",
        ] {
            assert!(labels.contains(&probe), "missing {probe:?}");
        }
        assert!(!labels.contains(&"mockup.png"));
        assert!(!labels.iter().any(|s| ["## ", "**", "`"].iter().any(|&marker| s.contains(marker))));
        let steps = ["✓", "Shape rectangle", "!", "Shape missing", "…", "Load assets"];
        let states: Vec<_> = tree_order_nodes(tree)
            .into_iter()
            .filter(|(_, n)| n.role() == AkRole::Label)
            .filter_map(|(_, n)| steps.iter().copied().find(|s| n.label() == Some(*s) || n.value() == Some(*s)))
            .collect();
        assert_eq!(states, steps, "each expanded step has its own state before its title");
        for (id, name) in [(toggle, group), (export, "Export")] {
            let (actual, node) = accesskit_button(tree, name);
            assert_eq!(*actual, id);
            assert!(node.supports_action(AkAction::Focus) && node.supports_action(AkAction::Click));
            assert!(!node.is_disabled());
            if id == toggle {
                assert_eq!(node.is_expanded(), Some(true));
            }
        }
        for (name, disabled) in [("Show 1 layer", false), ("Layer Hero Card: select it", false), ("Show", false), ("Undo", true)] {
            assert_eq!(accesskit_button(tree, name).1.is_disabled(), disabled);
        }
    }

    #[test]
    fn offscreen_chat_entries_keep_their_controls_step_states_and_focus() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, TreeId};
        use figcraft_agent::readonly::OfferedAsset;

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, Tokens::light());
        app.chat.entries = vec![
            Entry::User("First prompt".into()),
            Entry::Assistant("First reply".into()),
            Entry::Tool {
                title: "shape.rectangle".into(),
                step_title: None,
                label: String::new(),
                summary: "Created header frame 1200x64".into(),
                step_summary: None,
                raw: String::new(),
                state: ToolState::Ok,
                layers: vec![42],
            },
            Entry::Tool {
                title: "shape.missing".into(),
                step_title: None,
                label: String::new(),
                summary: "Layer not found".into(),
                step_summary: None,
                raw: String::new(),
                state: ToolState::Failed,
                layers: vec![],
            },
            Entry::Refs {
                layers: vec![LayerRef { id: 7, name: "Hero Card".into() }],
                images: vec!["mockup.png".into()],
                skills: vec!["audit".into()],
            },
            Entry::Tool {
                title: "load.assets".into(),
                step_title: None,
                label: String::new(),
                summary: String::new(),
                step_summary: None,
                raw: String::new(),
                state: ToolState::Running,
                layers: vec![],
            },
            Entry::Assistant("## Layout summary\n\n- Updated **Header** with `24px` padding\n\n```css\n.header { padding: 24px; }\n```".into()),
            Entry::Changes { layers: vec![99], steps: 1, depth: 1, undone: false, live: false },
            Entry::Exports {
                assets: vec![OfferedAsset { id: 1, name: "App Icon".into(), kind: "export".into(), exports: vec!["PNG 2x".into()] }],
                document: Some(1),
                jobs: None,
                roots: Vec::new(),
            },
        ];
        for i in 0..30 {
            app.chat.entries.push(Entry::Assistant(format!("Filler answer {i}.\nSecond line {i}.")));
        }
        let mut frame = |offset, events| chat_frame(&mut app, &ctx, 900.0, offset, events);
        let tree = |out: egui::FullOutput| out.platform_output.accesskit_update.expect("chat tree");
        let request = |id: NodeId, action| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None })]
        };
        let group = "2 steps, 1 failed";
        // Populate the normal height cache before an accessibility client connects.
        let _ = frame(None, vec![]);
        let _ = frame(None, vec![]);
        ctx.enable_accesskit();
        let initial = tree(frame(None, vec![]).0);
        let toggle = accesskit_button(&initial, group).0;
        let export = accesskit_button(&initial, "Export").0;
        for id in [toggle, accesskit_button(&initial, "Running Load assets").0] {
            let _ = frame(None, request(id, AkAction::Click));
        }
        let drawn = frame(None, vec![]).0;
        assert!(visible_text_span(&drawn, group).is_some());
        assert!(visible_text_span(&drawn, "Export").is_some());
        let _ = frame(Some(10_000.0), vec![]);
        let hidden = frame(None, vec![]).0;
        assert!(visible_text_span(&hidden, group).is_none());
        assert!(visible_text_span(&hidden, "Export").is_none());
        assert!(visible_text_span(&hidden, "Layout summary").is_none());
        for snapshot in [tree(drawn), tree(hidden)] {
            assert_chat_a11y_tree(&snapshot, group, toggle, export);
        }
        for (id, label) in [(export, "Export"), (toggle, group)] {
            let _ = frame(Some(10_000.0), vec![]);
            assert!(visible_text_span(&frame(None, vec![]).0, label).is_none());
            assert!(frame(None, request(id, AkAction::Focus)).1.is_none(), "focus does not activate a control");
            for _ in 0..40 {
                let _ = frame(None, vec![]);
            }
            let revealed = frame(None, vec![]).0;
            assert!(visible_text_span(&revealed, label).is_some(), "focus reveals {label}");
            let revealed = tree(revealed);
            assert_eq!(revealed.focus, id);
            assert_eq!(accesskit_button(&revealed, label).0, id);
        }
        let _ = frame(Some(10_000.0), vec![]);
        assert!(visible_text_span(&frame(None, vec![]).0, group).is_none());
        assert!(matches!(frame(None, request(export, AkAction::Click)).1, Some(Action::ExportAssets(8))));
        let _ = frame(None, request(toggle, AkAction::Click));
        let collapsed = tree(frame(None, vec![]).0);
        assert_eq!(accesskit_button(&collapsed, group).1.is_expanded(), Some(false));
    }

    #[test]
    fn chat_entry_spacing_matches_outer_list_without_extra_push_id_gap() {
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        crate::theme::apply(&ctx, Tokens::light());
        app.chat.entries.push(Entry::User("First user bubble".into()));
        app.chat.entries.push(Entry::User("Second user bubble".into()));
        app.chat.entries.push(Entry::Note("First note line".into()));
        app.chat.entries.push(Entry::Note("Second note line".into()));
        app.chat.entries.push(Entry::Stats { secs: 2, tokens: 120 });
        app.chat.entries.push(Entry::Stats { secs: 4, tokens: 240 });
        app.chat.entries.push(Entry::Assistant("First assistant reply".into()));
        app.chat.entries.push(Entry::Assistant("Second assistant reply".into()));

        let mut item_spacing_y = 0.0_f32;
        let mut shapes = Vec::new();
        for _ in 0..3 {
            app.before_input(&ctx);
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                ui.set_width(280.0);
                item_spacing_y = ui.spacing().item_spacing.y;
                let t = Tokens::get(ui.ctx());
                let mut action = None;
                app.chat.messages(ui, &t, &mut action);
            });
            out.textures_delta.clear();
            shapes = crate::live_tests::flat(&out.shapes);
        }
        let text_rect = |needle: &str| {
            crate::live_tests::texts(&shapes)
                .into_iter()
                .find(|(t, _, _)| t == needle)
                .map(|(_, pos, size)| egui::Rect::from_min_size(pos, size))
                .unwrap_or_else(|| panic!("expected text {needle:?}"))
        };
        let u1 = text_rect("First user bubble");
        let u2 = text_rect("Second user bubble");
        // A user bubble is followed by 10 pt plus one item spacing.
        let user_gap = (u2.top() - 7.0) - (u1.bottom() + 7.0);
        let expected_user_gap = 10.0 + item_spacing_y;
        assert!(
            (user_gap - expected_user_gap).abs() <= 1.5,
            "a user bubble must be followed by 10 pt plus one item spacing ({expected_user_gap} pt), got {user_gap} pt (u1={u1:?}, u2={u2:?})"
        );

        let n1 = text_rect("First note line");
        let n2 = text_rect("Second note line");
        // A note is followed by 8 pt plus one item spacing.
        let note_gap = n2.top() - n1.bottom();
        let expected_note_gap = 8.0 + item_spacing_y;
        assert!(
            (note_gap - expected_note_gap).abs() <= 1.5,
            "a note must be followed by 8 pt plus one item spacing ({expected_note_gap} pt), got {note_gap} pt (n1={n1:?}, n2={n2:?})"
        );

        let s1 = text_rect(&stats_line(2, 120));
        let s2 = text_rect(&stats_line(4, 240));
        // A stats line is followed by 6 pt plus one item spacing.
        let stats_gap = s2.top() - s1.bottom();
        let expected_stats_gap = 6.0 + item_spacing_y;
        assert!(
            (stats_gap - expected_stats_gap).abs() <= 1.5,
            "a stats line must be followed by 6 pt plus one item spacing ({expected_stats_gap} pt), got {stats_gap} pt (s1={s1:?}, s2={s2:?})"
        );

        let a1 = text_rect("First assistant reply");
        let a2 = text_rect("Second assistant reply");
        // An assistant entry's Copy button is followed by 6 pt plus one item spacing.
        let copy1 = crate::live_tests::texts(&shapes)
            .into_iter()
            .filter(|(t, pos, _)| t == "Copy" && pos.y > a1.bottom() && pos.y < a2.top())
            .map(|(_, pos, size)| egui::Rect::from_min_size(pos, size))
            .next()
            .expect("Copy button between first and second assistant entries");
        let after_copy_gap = a2.top() - copy1.bottom();
        let expected_after_copy = 6.0 + item_spacing_y;
        assert!(
            (after_copy_gap - expected_after_copy).abs() <= 2.5,
            "an assistant Copy button must be followed by 6 pt plus one item spacing ({expected_after_copy} pt), got {after_copy_gap} pt (copy1={copy1:?}, a2={a2:?})"
        );
    }

    #[test]
    fn accessible_long_chat_caches_markdown_and_skips_offscreen_text_shaping() {
        let measure = |turns: usize| -> (usize, usize) {
            let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
            let ctx = crate::framework::headless_context();
            ctx.enable_accesskit();
            crate::theme::apply(&ctx, Tokens::light());
            for i in 0..turns {
                app.chat.entries.push(Entry::User(format!("Prompt {i} requesting a responsive card layout.")));
                app.chat.entries.push(Entry::Assistant(format!(
                    "## Summary {i}\n\n- Adjusted **Card {i}** with `16px` padding.\n- Aligned typography cleanly.\n\n```css\n.card-{i} {{ padding: 16px; }}\n```"
                )));
                app.chat.entries.push(Entry::Stats { secs: 2, tokens: 120 + i as u64 });
            }
            // Warm up layout heights and parsed markdown cache.
            let _ = chat_frame(&mut app, &ctx, 280.0, None, vec![]);
            let _ = chat_frame(&mut app, &ctx, 280.0, None, vec![]);

            MARKDOWN_PARSE_COUNT.with(|c| c.set(0));
            let _ = crate::controls::take_caption_shape_count();
            let (out, _) = chat_frame(&mut app, &ctx, 280.0, None, vec![]);
            let parses = MARKDOWN_PARSE_COUNT.with(|c| c.get());
            let shapes = crate::controls::take_caption_shape_count();
            let tree = out.platform_output.accesskit_update.expect("AccessKit tree");
            assert!(
                tree.nodes.iter().any(|(_, n)| n.value().or(n.label()) == Some("Summary 0")),
                "first offscreen assistant heading must remain in AccessKit"
            );
            (parses, shapes)
        };

        let (parses_short, shapes_short) = measure(40);
        let (parses_long, shapes_long) = measure(200);
        assert_eq!(parses_short, 0, "unchanged assistant answers must not re-parse markdown on subsequent accessible frames");
        assert_eq!(parses_long, 0, "unchanged assistant answers must not re-parse markdown on subsequent accessible frames");
        assert!(shapes_short > 0, "visible chat captions must still shape text");
        assert!(
            shapes_long <= shapes_short + 8,
            "offscreen chat entries must skip text shaping on subsequent accessible frames: 40 turns={shapes_short}, 200 turns={shapes_long}"
        );
    }

    #[test]
    fn focusing_controls_in_tall_offscreen_chat_entry_reveals_actual_button_without_fighting_scroll() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, Role as AkRole, TreeId};

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let viewport_h = 280.0_f32;
        let filler = (0..18).map(|n| format!("Spacer note line {n} pushing the tall answers below the viewport.")).collect::<Vec<_>>().join("\n");
        let tall_paragraphs = |tag: &str| {
            (0..28)
                .map(|n| {
                    format!(
                        "{tag} paragraph {n}: detailed layout explanation wrapping across the chat column so this single entry exceeds the viewport."
                    )
                })
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let tall_plain = tall_paragraphs("Plain tall reply");
        let tall_with_code = format!("```css\n.hero {{ gap: 16px; }}\n```\n\n{}", tall_paragraphs("Code tall reply"));
        app.chat.entries = vec![
            Entry::User("Top prompt".into()),
            Entry::Assistant("Top short reply.".into()),
            Entry::Note(filler.clone()),
            Entry::Assistant(tall_plain),
            Entry::Assistant(tall_with_code),
            Entry::Note(filler),
            Entry::Assistant("Trailing reply one.\nSecond trailing line.".into()),
            Entry::Assistant("Trailing reply two.\nSecond trailing line.".into()),
        ];

        let mut frame = |offset, events| chat_frame(&mut app, &ctx, viewport_h, offset, events).0;
        let request = |id: NodeId, action| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None })]
        };
        let node_bounds = |tree: &egui::accesskit::TreeUpdate, id: NodeId| {
            let b = tree.nodes.iter().find(|(nid, _)| *nid == id).expect("node in AccessKit tree").1.bounds().expect("node bounds");
            egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
        };
        let has_drawn_copy_inside = |out: &egui::FullOutput, rect: egui::Rect| {
            fn find(shape: &egui::Shape, clip: egui::Rect, rect: egui::Rect) -> bool {
                match shape {
                    egui::Shape::Vec(shapes) => shapes.iter().any(|s| find(s, clip, rect)),
                    egui::Shape::Text(t) if t.galley.text() == "Copy" => {
                        let center = t.pos + t.galley.size() * 0.5;
                        clip.contains(center) && rect.expand(1.0).contains(center)
                    }
                    _ => false,
                }
            }
            out.shapes.iter().any(|s| find(&s.shape, s.clip_rect, rect))
        };

        // Populate height cache at the top of the conversation.
        let _ = frame(Some(0.0), vec![]);
        let _ = frame(Some(0.0), vec![]);
        let initial = frame(None, vec![]);
        let initial_tree = initial.platform_output.accesskit_update.expect("initial AccessKit tree");
        let copy_ids: Vec<NodeId> = tree_order_nodes(&initial_tree)
            .into_iter()
            .filter_map(|(id, n)| (n.role() == AkRole::Button && n.label() == Some("Copy")).then_some(id))
            .collect();
        // Order: [0] Top short reply Copy, [1] tall_plain bottom Copy, [2] tall_with_code top code-copy,
        //        [3] tall_with_code bottom Copy, [4..=5] trailing replies Copy.
        assert_eq!(copy_ids.len(), 6, "expected Copy buttons for every reply and fenced code block");
        let top_copy_id = copy_ids[0];
        let tall_plain_copy_id = copy_ids[1];
        let tall_code_copy_id = copy_ids[2];
        let tall_bottom_copy_id = copy_ids[3];

        // Confirm the tall entries truly exceed the viewport and sit below it initially.
        let tall_plain_placeholder = node_bounds(&initial_tree, tall_plain_copy_id);
        let tall_code_placeholder = node_bounds(&initial_tree, tall_bottom_copy_id);
        assert!(tall_plain_placeholder.height() > viewport_h, "plain tall reply must exceed viewport height");
        assert!(tall_code_placeholder.height() > viewport_h, "code tall reply must exceed viewport height");
        assert!(tall_plain_placeholder.min.y > viewport_h, "tall replies must begin below the viewport");

        // 1. AccessKit Action::Focus from above on the tall reply's bottom Copy button reveals the actual button.
        let _ = frame(None, request(tall_bottom_copy_id, AkAction::Focus));
        for _ in 0..45 {
            let _ = frame(None, vec![]);
        }
        let settled = frame(None, vec![]);
        let settled_tree = settled.platform_output.accesskit_update.as_ref().expect("settled tree");
        assert_eq!(settled_tree.focus, tall_bottom_copy_id, "focus must remain on the bottom Copy button with the same NodeId");
        let focused_egui_id = ctx.memory(|m| m.focused()).expect("focused egui Id");
        let bottom_rect = ctx.read_response(focused_egui_id).expect("focused Copy response").rect;
        assert!(bottom_rect.height() < viewport_h, "focused control must report its own button rect, not the tall entry rect: {bottom_rect:?}");
        assert!(
            bottom_rect.min.y >= 0.0 && bottom_rect.max.y <= viewport_h,
            "bottom Copy button must be inside the visible viewport [0, {viewport_h}], got {bottom_rect:?}"
        );
        assert!(has_drawn_copy_inside(&settled, bottom_rect), "bottom Copy button must be painted inside its revealed bounds");

        // 2. Subsequent user mouse-wheel scrolling away (both partially and completely offscreen) must not snap back.
        let mid = pos2(140.0, viewport_h * 0.5);
        let _ = frame(None, vec![egui::Event::PointerMoved(mid)]);
        let wheel_up = |dy| {
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Wheel,
                delta: vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        let _ = frame(None, wheel_up(viewport_h * 2.0));
        for _ in 0..30 {
            let _ = frame(None, vec![]);
        }
        let after_partial_wheel = frame(None, vec![]);
        let after_partial_tree = after_partial_wheel.platform_output.accesskit_update.as_ref().expect("after-partial-wheel tree");
        assert_eq!(after_partial_tree.focus, tall_bottom_copy_id, "mouse-wheel scrolling keeps focus on the button");
        let partial_away_rect = ctx.read_response(focused_egui_id).expect("scrolled-away Copy response").rect;
        assert!(partial_away_rect.min.y > viewport_h, "user mouse-wheel scroll must not snap back to the focused Copy button: {partial_away_rect:?}");
        assert!(!has_drawn_copy_inside(&after_partial_wheel, bottom_rect), "Copy button must remain scrolled out of view");

        for _ in 0..6 {
            let _ = frame(None, wheel_up(viewport_h * 4.0));
        }
        for _ in 0..30 {
            let _ = frame(None, vec![]);
        }
        let after_full_wheel = frame(None, vec![]);
        let after_full_tree = after_full_wheel.platform_output.accesskit_update.as_ref().expect("after-full-wheel tree");
        assert_eq!(after_full_tree.focus, tall_bottom_copy_id, "scrolling the focused entry completely offscreen keeps focus");
        let full_away_rect = ctx.read_response(focused_egui_id).expect("offscreen Copy response").rect;
        assert!(full_away_rect.min.y > viewport_h, "scrolling the focused tall entry completely offscreen must not snap back: {full_away_rect:?}");

        // 3. Keyboard Tab from the visible reply above into the tall offscreen plain reply reveals its bottom Copy button.
        let _ = frame(Some(0.0), vec![]);
        let _ = frame(None, request(top_copy_id, AkAction::Focus));
        for _ in 0..10 {
            let _ = frame(None, vec![]);
        }
        let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let _ = frame(None, vec![tab(true), tab(false)]);
        for _ in 0..45 {
            let _ = frame(None, vec![]);
        }
        let tabbed = frame(None, vec![]);
        let tabbed_tree = tabbed.platform_output.accesskit_update.as_ref().expect("tabbed tree");
        assert_eq!(tabbed_tree.focus, tall_plain_copy_id, "Tab from above must focus the tall offscreen reply's Copy button");
        let tabbed_egui_id = ctx.memory(|m| m.focused()).expect("tabbed egui Id");
        let tabbed_rect = ctx.read_response(tabbed_egui_id).expect("tabbed Copy response").rect;
        assert!(tabbed_rect.height() < viewport_h, "tabbed Copy button must use its own rect: {tabbed_rect:?}");
        assert!(
            tabbed_rect.min.y >= 0.0 && tabbed_rect.max.y <= viewport_h,
            "Tab into a tall offscreen reply must scroll its bottom Copy button into view [0, {viewport_h}], got {tabbed_rect:?}"
        );
        assert!(has_drawn_copy_inside(&tabbed, tabbed_rect), "tabbed Copy button must be painted inside its revealed bounds");

        // 4. Focusing a control near the top of the tall reply from below reveals that top button too.
        let _ = frame(Some(10_000.0), vec![]);
        let below_tree = frame(None, vec![]).platform_output.accesskit_update.expect("below tree");
        assert!(node_bounds(&below_tree, tall_code_copy_id).max.y < 0.0, "tall reply must lie above the viewport when scrolled to the bottom");
        let _ = frame(None, request(tall_code_copy_id, AkAction::Focus));
        for _ in 0..45 {
            let _ = frame(None, vec![]);
        }
        let top_revealed = frame(None, vec![]);
        let top_revealed_tree = top_revealed.platform_output.accesskit_update.as_ref().expect("top revealed tree");
        assert_eq!(top_revealed_tree.focus, tall_code_copy_id);
        let code_copy_egui_id = ctx.memory(|m| m.focused()).expect("code-copy egui Id");
        let code_copy_rect = ctx.read_response(code_copy_egui_id).expect("code-copy response").rect;
        assert!(code_copy_rect.height() < viewport_h);
        assert!(
            code_copy_rect.min.y >= 0.0 && code_copy_rect.max.y <= viewport_h,
            "top code-block Copy button must be revealed when focused from below [0, {viewport_h}], got {code_copy_rect:?}"
        );
        assert!(has_drawn_copy_inside(&top_revealed, code_copy_rect), "top code-block Copy button must be painted inside its revealed bounds");
    }

    fn accesskit_label_id(tree: &egui::accesskit::TreeUpdate, text: &str) -> egui::accesskit::NodeId {
        tree.nodes
            .iter()
            .find_map(|(id, n)| (n.role() == egui::accesskit::Role::Label && (n.value() == Some(text) || n.label() == Some(text))).then_some(*id))
            .unwrap_or_else(|| panic!("missing Role::Label node for {text:?}"))
    }

    fn accesskit_selectable_id(tree: &egui::accesskit::TreeUpdate, label: &str, value: &str) -> egui::accesskit::NodeId {
        tree.nodes
            .iter()
            .find_map(|(id, n)| (n.role() == egui::accesskit::Role::Label && n.label() == Some(label) && n.value() == Some(value)).then_some(*id))
            .unwrap_or_else(|| panic!("missing selectable text node ({label:?}, {value:?})"))
    }

    fn accesskit_node_rect(tree: &egui::accesskit::TreeUpdate, id: egui::accesskit::NodeId) -> egui::Rect {
        let b =
            tree.nodes.iter().find(|(nid, _)| *nid == id).unwrap_or_else(|| panic!("missing AccessKit node {id:?}")).1.bounds().expect("node bounds");
        egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
    }

    #[test]
    fn chat_text_and_controls_preserve_accesskit_node_ids_across_scrolling() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, TreeId};
        use figcraft_agent::readonly::OfferedAsset;

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let assets: Vec<OfferedAsset> = (0..9)
            .map(|k| OfferedAsset { id: k as u64 + 1, name: format!("Asset {k}"), kind: "export".into(), exports: vec!["PNG 2x".into()] })
            .collect();
        let stats_text = stats_line(3, 420);
        let assistant_code = ".panel { padding: 12px; }";
        let standalone_code = "const gap = 16;";
        let error_text = "Connection timed out after 30 seconds.";
        app.chat.entries = vec![
            Entry::Refs {
                layers: vec![LayerRef { id: 7, name: "Hero Card".into() }],
                images: vec!["wireframe.png".into()],
                skills: vec!["spacing".into()],
            },
            Entry::User("First user request text".into()),
            Entry::Tool {
                title: "shape.rectangle".into(),
                step_title: None,
                label: String::new(),
                summary: "Created hero banner".into(),
                step_summary: None,
                raw: String::new(),
                state: ToolState::Ok,
                layers: vec![42],
            },
            Entry::Tool {
                title: "shape.missing".into(),
                step_title: None,
                label: String::new(),
                summary: "Missing target layer".into(),
                step_summary: None,
                raw: String::new(),
                state: ToolState::Failed,
                layers: vec![],
            },
            Entry::Assistant(format!(
                "## Section Heading\n\nFirst assistant paragraph text.\n\n- Bullet item detail\n\nSecond assistant paragraph text.\n\n```css\n{assistant_code}\n```"
            )),
            Entry::Note("Turn paused by user.".into()),
            Entry::Stats { secs: 3, tokens: 420 },
            Entry::Changes { layers: vec![99], steps: 1, depth: 1, undone: false, live: false },
            Entry::Exports { assets, document: Some(1), jobs: None, roots: Vec::new() },
            Entry::Code { language: "js".into(), code: standalone_code.into() },
            Entry::Error(error_text.into()),
            Entry::User("Latest editable user prompt".into()),
        ];
        for i in 0..35 {
            app.chat.entries.push(Entry::Assistant(format!("Filler answer {i} line one.\nFiller answer {i} line two.")));
        }

        // Render tall enough at the top to draw every entry under test onscreen at once.
        let mut frame = |height, offset, events| chat_frame(&mut app, &ctx, height, offset, events).0;
        let click = |id: NodeId| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::Click,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })]
        };
        let _ = frame(1800.0, Some(0.0), vec![]);
        let initial_tree = frame(1800.0, Some(0.0), vec![]).platform_output.accesskit_update.expect("initial tree");
        let tool_toggle_id = accesskit_button(&initial_tree, "2 steps, 1 failed").0;
        let more_offer_id = accesskit_button(&initial_tree, "+1 more").0;
        let _ = frame(1800.0, Some(0.0), click(tool_toggle_id));
        let _ = frame(1800.0, Some(0.0), click(more_offer_id));
        let _ = frame(1800.0, Some(0.0), vec![]);
        let onscreen_before_out = frame(1800.0, Some(0.0), vec![]);
        assert!(visible_text_span(&onscreen_before_out, "First user request text").is_some());
        assert!(visible_text_span(&onscreen_before_out, "First assistant paragraph text.").is_some());
        assert!(visible_text_span(&onscreen_before_out, "Asset 8 · PNG 2x").is_some());
        assert!(visible_text_span(&onscreen_before_out, "Latest editable user prompt").is_some());

        let snapshot = |tree: &egui::accesskit::TreeUpdate| -> Vec<(&'static str, NodeId)> {
            vec![
                ("ref-skill", accesskit_button(tree, "Layer /spacing: select it").0),
                ("ref-image", accesskit_label_id(tree, "Attached image wireframe.png")),
                ("ref-layer", accesskit_button(tree, "Layer Hero Card: select it").0),
                ("user-text-0", accesskit_label_id(tree, "First user request text")),
                ("tool-toggle", accesskit_button(tree, "2 steps, 1 failed").0),
                ("tool-state-ok", accesskit_label_id(tree, "✓")),
                ("tool-title-0", accesskit_label_id(tree, "Shape rectangle")),
                ("tool-summary-0", accesskit_label_id(tree, "Created hero banner")),
                ("tool-layers-0", accesskit_button(tree, "Show 1 layer").0),
                ("tool-state-fail", accesskit_label_id(tree, "!")),
                ("tool-title-1", accesskit_label_id(tree, "Shape missing")),
                ("tool-summary-1", accesskit_label_id(tree, "Missing target layer")),
                ("assistant-heading", accesskit_label_id(tree, "Section Heading")),
                ("assistant-para-1", accesskit_label_id(tree, "First assistant paragraph text.")),
                ("assistant-bullet-mark", accesskit_label_id(tree, "•")),
                ("assistant-bullet-body", accesskit_label_id(tree, "Bullet item detail")),
                ("assistant-para-2", accesskit_label_id(tree, "Second assistant paragraph text.")),
                ("assistant-code-lang", accesskit_label_id(tree, "css")),
                ("assistant-code-body", accesskit_selectable_id(tree, "Code", assistant_code)),
                ("note", accesskit_label_id(tree, "Turn paused by user.")),
                ("stats", accesskit_label_id(tree, &stats_text)),
                ("changes-status", accesskit_label_id(tree, "Changed 1 layer")),
                ("changes-show", accesskit_button(tree, "Show").0),
                ("changes-undo", accesskit_button(tree, "Undo").0),
                ("export-title", accesskit_label_id(tree, "Ready to export")),
                ("export-row-0", accesskit_label_id(tree, "Asset 0 · PNG 2x")),
                ("export-more", accesskit_button(tree, "+1 more").0),
                ("export-row-more-0", accesskit_label_id(tree, "Asset 8 · PNG 2x")),
                ("export-btn", accesskit_button(tree, "Export").0),
                ("export-notice", accesskit_label_id(tree, "Nothing is written until you export.")),
                ("standalone-code-lang", accesskit_label_id(tree, "js")),
                ("standalone-code-body", accesskit_selectable_id(tree, "Code", standalone_code)),
                ("error-title", accesskit_label_id(tree, "Something went wrong")),
                ("error-body", accesskit_selectable_id(tree, "Something went wrong", error_text)),
                ("error-retry", accesskit_button(tree, "Try again").0),
                ("error-settings", accesskit_button(tree, "Check the connection").0),
                ("user-text-last", accesskit_label_id(tree, "Latest editable user prompt")),
                ("user-edit", accesskit_button(tree, "Edit").0),
            ]
        };

        let copy_button_ids = |tree: &egui::accesskit::TreeUpdate| -> Vec<NodeId> {
            tree_order_nodes(tree)
                .into_iter()
                .filter_map(|(id, n)| (n.role() == egui::accesskit::Role::Button && n.label() == Some("Copy")).then_some(id))
                .collect()
        };

        let before_tree = onscreen_before_out.platform_output.accesskit_update.expect("onscreen tree before");
        let before_ids = snapshot(&before_tree);
        let before_copies = copy_button_ids(&before_tree);
        assert!(before_copies.len() >= 3, "expected assistant code Copy, assistant reply Copy, and standalone code Copy");

        // Scroll far past all tested entries in a compact viewport so every one of them goes through offscreen_entry_a11y.
        let _ = frame(280.0, Some(10_000.0), vec![]);
        let offscreen_out = frame(280.0, None, vec![]);
        assert!(visible_text_span(&offscreen_out, "First user request text").is_none());
        assert!(visible_text_span(&offscreen_out, "First assistant paragraph text.").is_none());
        assert!(visible_text_span(&offscreen_out, "Latest editable user prompt").is_none());
        let offscreen_tree = offscreen_out.platform_output.accesskit_update.expect("offscreen tree");
        let offscreen_ids = snapshot(&offscreen_tree);
        assert_eq!(offscreen_ids, before_ids, "every chat text node and control must keep the exact same NodeId when scrolled offscreen");
        assert_eq!(copy_button_ids(&offscreen_tree), before_copies, "every Copy button must keep the exact same NodeId when scrolled offscreen");

        // Scroll back to the top so every entry is drawn onscreen again.
        let _ = frame(1800.0, Some(0.0), vec![]);
        let onscreen_after_out = frame(1800.0, Some(0.0), vec![]);
        assert!(visible_text_span(&onscreen_after_out, "First assistant paragraph text.").is_some());
        assert!(visible_text_span(&onscreen_after_out, "Latest editable user prompt").is_some());
        let after_tree = onscreen_after_out.platform_output.accesskit_update.expect("onscreen tree after");
        let after_ids = snapshot(&after_tree);
        assert_eq!(after_ids, before_ids, "every chat text node and control must keep the exact same NodeId when scrolled back onscreen");
        assert_eq!(copy_button_ids(&after_tree), before_copies, "every Copy button must keep the exact same NodeId when scrolled back onscreen");
    }

    #[test]
    fn scroll_into_view_on_tall_offscreen_chat_entry_reveals_requested_paragraph_without_fighting_scroll() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, TreeId};

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let viewport_h = 280.0_f32;
        let spacer = (0..18).map(|n| format!("Spacer note line {n} separating the tall reply from the viewport.")).collect::<Vec<_>>().join("\n");
        let first_para = "First tall paragraph: opening summary that must appear inside the viewport when scrolled into view.";
        let mid_para = "Middle tall paragraph 14: deep inside the body of the tall assistant answer far below the first paragraph.";
        let last_para = "Final tall paragraph: closing recommendation right before the trailing fenced code snippet.";
        let trailing_code = "let reveal_code = true;\nprintln!(\"visible\");";
        let mut body_parts = vec![first_para.to_string()];
        for n in 1..28 {
            if n == 14 {
                body_parts.push(mid_para.to_string());
            } else {
                body_parts.push(format!("Filler tall paragraph {n}: detailed explanation wrapping across the column to make this reply very tall."));
            }
        }
        body_parts.push(last_para.to_string());
        body_parts.push(format!("```rust\n{trailing_code}\n```"));

        app.chat.entries = vec![
            Entry::User("Opening prompt".into()),
            Entry::Assistant("Short top reply.".into()),
            Entry::Note(spacer.clone()),
            Entry::Assistant(body_parts.join("\n\n")),
            Entry::Note(spacer),
            Entry::Assistant("Bottom reply one.\nSecond bottom line.".into()),
            Entry::Assistant("Bottom reply two.\nSecond bottom line.".into()),
        ];

        let mut frame = |offset, events| chat_frame(&mut app, &ctx, viewport_h, offset, events).0;
        let scroll_request = |id: NodeId| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::ScrollIntoView,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })]
        };
        let wheel = |dy| {
            vec![
                egui::Event::PointerMoved(pos2(140.0, viewport_h * 0.5)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Wheel,
                    delta: vec2(0.0, dy),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };

        // Populate height cache at the top of the conversation.
        let _ = frame(Some(0.0), vec![]);
        let _ = frame(Some(0.0), vec![]);
        let initial_tree = frame(None, vec![]).platform_output.accesskit_update.expect("initial tree");
        let first_id = accesskit_label_id(&initial_tree, first_para);
        let mid_id = accesskit_label_id(&initial_tree, mid_para);
        let last_id = accesskit_label_id(&initial_tree, last_para);
        let code_id = accesskit_selectable_id(&initial_tree, "Code", trailing_code);

        // Confirm the tall reply is > 2x viewport height and starts offscreen below.
        let placeholder = accesskit_node_rect(&initial_tree, first_id);
        assert!(placeholder.height() > viewport_h * 2.0, "tall reply must exceed 2x viewport height: {placeholder:?}");
        assert!(placeholder.min.y > viewport_h, "tall reply must begin below the viewport: {placeholder:?}");

        // 1. ScrollIntoView on the FIRST paragraph from above must reveal the first paragraph (NOT the middle of the reply).
        let _ = frame(None, scroll_request(first_id));
        let _ = frame(None, vec![]);
        let revealed_first = frame(None, vec![]);
        let first_tree = revealed_first.platform_output.accesskit_update.as_ref().expect("revealed first tree");
        assert_eq!(accesskit_label_id(first_tree, first_para), first_id, "first paragraph must keep the same NodeId");
        let first_rect = accesskit_node_rect(first_tree, first_id);
        assert!(first_rect.height() < viewport_h, "first paragraph must report its own rect, not the tall entry rect: {first_rect:?}");
        assert!(
            first_rect.min.y >= 0.0 && first_rect.max.y <= viewport_h,
            "first paragraph must lie inside the visible viewport [0, {viewport_h}], got {first_rect:?}"
        );
        assert!(visible_text_span(&revealed_first, "First tall paragraph:").is_some(), "first paragraph must be visibly painted");
        let mid_rect = accesskit_node_rect(first_tree, mid_id);
        assert!(mid_rect.min.y > viewport_h, "revealing the first paragraph must not jump to the middle of the tall reply: {mid_rect:?}");

        // 2. Subsequent user mouse-wheel scrolling away must not snap back to the paragraph.
        let _ = frame(None, wheel(-viewport_h * 3.0));
        for _ in 0..10 {
            let _ = frame(None, vec![]);
        }
        let after_wheel = frame(None, vec![]);
        let after_wheel_tree = after_wheel.platform_output.accesskit_update.as_ref().expect("after-wheel tree");
        let moved_first_rect = accesskit_node_rect(after_wheel_tree, first_id);
        assert!(moved_first_rect.max.y < 0.0, "mouse-wheel scroll away must not snap back to the first paragraph: {moved_first_rect:?}");

        // 3. ScrollIntoView on the LAST paragraph and trailing code block from above reveals each inside the viewport.
        for (target_id, probe, is_code) in [(last_id, "Final tall paragraph:", false), (code_id, "let reveal_code = true;", true)] {
            let _ = frame(Some(0.0), vec![]);
            let _ = frame(None, vec![]);
            let _ = frame(None, scroll_request(target_id));
            let _ = frame(None, vec![]);
            let revealed = frame(None, vec![]);
            let tree = revealed.platform_output.accesskit_update.as_ref().expect("revealed trailing tree");
            if is_code {
                assert_eq!(accesskit_selectable_id(tree, "Code", trailing_code), target_id, "code block must keep its NodeId");
            } else {
                assert_eq!(accesskit_label_id(tree, last_para), target_id, "last paragraph must keep its NodeId");
            }
            let rect = accesskit_node_rect(tree, target_id);
            assert!(
                rect.min.y >= 0.0 && rect.max.y <= viewport_h,
                "ScrollIntoView from above must place {probe:?} inside [0, {viewport_h}], got {rect:?}"
            );
            assert!(visible_text_span(&revealed, probe).is_some(), "{probe:?} must be visibly painted");
        }

        // 4. From below the tall reply, ScrollIntoView on the LAST paragraph and on the FIRST paragraph each reveal the requested target.
        for (target_id, full_text, probe) in [(last_id, last_para, "Final tall paragraph:"), (first_id, first_para, "First tall paragraph:")] {
            let _ = frame(Some(10_000.0), vec![]);
            let below_tree = frame(None, vec![]).platform_output.accesskit_update.expect("below tree");
            assert!(accesskit_node_rect(&below_tree, target_id).max.y < 0.0, "tall reply must lie above the viewport at the bottom");
            let _ = frame(None, scroll_request(target_id));
            let _ = frame(None, vec![]);
            let revealed = frame(None, vec![]);
            let tree = revealed.platform_output.accesskit_update.as_ref().expect("revealed from below tree");
            assert_eq!(accesskit_label_id(tree, full_text), target_id, "{probe:?} must keep its NodeId when revealed from below");
            let rect = accesskit_node_rect(tree, target_id);
            assert!(
                rect.min.y >= 0.0 && rect.max.y <= viewport_h,
                "ScrollIntoView from below must place {probe:?} inside [0, {viewport_h}], got {rect:?}"
            );
            assert!(visible_text_span(&revealed, probe).is_some(), "{probe:?} must be visibly painted when revealed from below");
        }

        // Mouse-wheel scroll down again after revealing from below must stay scrolled away.
        let _ = frame(None, wheel(-viewport_h * 3.0));
        for _ in 0..10 {
            let _ = frame(None, vec![]);
        }
        let final_out = frame(None, vec![]);
        let final_tree = final_out.platform_output.accesskit_update.as_ref().expect("final tree");
        assert!(accesskit_node_rect(final_tree, first_id).max.y < 0.0, "scrolling away after ScrollIntoView from below must not snap back");
    }

    fn visible_text_clip_rect(out: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
        fn find(shape: &egui::Shape, clip: egui::Rect, text: &str) -> Option<egui::Rect> {
            match shape {
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, clip, text)),
                egui::Shape::Text(t) => {
                    let value = t.galley.text();
                    let start = value[..value.find(text)?].chars().count();
                    let at = |i| t.pos + t.galley.pos_from_cursor(egui::text::CCursor::new(i)).center().to_vec2();
                    let (from, to) = (at(start), at(start + text.chars().count()));
                    (clip.contains(from) && clip.contains(to)).then_some(clip)
                }
                _ => None,
            }
        }
        out.shapes.iter().find_map(|s| find(&s.shape, s.clip_rect, text))
    }

    fn assert_nested_export_row_visible(
        out: &egui::FullOutput,
        viewport_h: f32,
        target_id: egui::accesskit::NodeId,
        more_id: egui::accesskit::NodeId,
        export_btn_id: egui::accesskit::NodeId,
        label: &str,
        context: &str,
    ) {
        let tree = out.platform_output.accesskit_update.as_ref().expect("settled tree");
        assert_eq!(accesskit_label_id(tree, label), target_id, "{context}: target export row must keep its AccessKit NodeId");
        let target_rect = accesskit_node_rect(tree, target_id);
        let more_rect = accesskit_node_rect(tree, more_id);
        let export_btn_rect = accesskit_node_rect(tree, export_btn_id);
        let card_list_min_y = more_rect.max.y;
        let card_list_max_y = export_btn_rect.min.y;
        assert!(
            card_list_max_y > 0.0 && card_list_min_y < viewport_h,
            "{context}: export card nested list [{card_list_min_y}, {card_list_max_y}] must stay visible inside [0, {viewport_h}]"
        );
        assert!(
            target_rect.min.y >= -0.5 && target_rect.max.y <= viewport_h + 0.5,
            "{context}: target row {label:?} must lie inside outer chat viewport [0, {viewport_h}], got {target_rect:?}"
        );
        assert!(
            target_rect.min.y >= card_list_min_y - 1.0 && target_rect.max.y <= card_list_max_y + 1.0,
            "{context}: target row {label:?} {target_rect:?} must lie inside nested export list slot [{card_list_min_y}, {card_list_max_y}]"
        );
        let clip = visible_text_clip_rect(out, label).unwrap_or_else(|| panic!("{context}: target row {label:?} must be visibly painted"));
        assert!(clip.height() <= 201.0, "{context}: nested export list clip rect must stay within 200pt max height, got {clip:?}");
        assert!(
            target_rect.min.y >= clip.min.y - 1.0 && target_rect.max.y <= clip.max.y + 1.0,
            "{context}: target row {label:?} {target_rect:?} must lie inside its nested list clip rect {clip:?}"
        );
    }

    #[test]
    fn scroll_into_view_on_nested_export_rows_keeps_card_and_target_visible() {
        use egui::accesskit::{Action as AkAction, ActionRequest, NodeId, TreeId};
        use figcraft_agent::readonly::OfferedAsset;

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let viewport_h = 280.0_f32;
        let spacer = (0..18).map(|n| format!("Spacer note line {n} separating the export card from the viewport.")).collect::<Vec<_>>().join("\n");
        let assets: Vec<OfferedAsset> = (0..28)
            .map(|k| OfferedAsset { id: k as u64 + 1, name: format!("Asset {k}"), kind: "export".into(), exports: vec!["PNG 2x".into()] })
            .collect();
        app.chat.entries = vec![
            Entry::User("Export everything".into()),
            Entry::Note(spacer.clone()),
            Entry::Exports { assets: assets.clone(), document: Some(1), jobs: None, roots: Vec::new() },
            Entry::Note(spacer),
            Entry::Assistant("Trailing summary line one.\nTrailing summary line two.".into()),
        ];

        let action_req = |action, id: NodeId| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None })]
        };
        let wheel = |dy| {
            vec![
                egui::Event::PointerMoved(pos2(140.0, viewport_h * 0.5)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Wheel,
                    delta: vec2(0.0, dy),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };

        // Expand the export offer and cache heights while scrolled to the top.
        let _ = chat_frame(&mut app, &ctx, viewport_h, Some(0.0), vec![]);
        let collapsed_tree = chat_frame(&mut app, &ctx, viewport_h, Some(0.0), vec![]).0.platform_output.accesskit_update.expect("collapsed tree");
        let more_id = accesskit_button(&collapsed_tree, "+20 more").0;
        let _ = chat_frame(&mut app, &ctx, viewport_h, Some(0.0), action_req(AkAction::Click, more_id));
        let _ = chat_frame(&mut app, &ctx, viewport_h, Some(0.0), vec![]);
        let initial_tree = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0.platform_output.accesskit_update.expect("expanded tree");

        let first_more_label = "Asset 8 · PNG 2x";
        let mid_more_label = "Asset 17 · PNG 2x";
        let last_more_label = "Asset 27 · PNG 2x";
        let first_more_id = accesskit_label_id(&initial_tree, first_more_label);
        let mid_more_id = accesskit_label_id(&initial_tree, mid_more_label);
        let last_more_id = accesskit_label_id(&initial_tree, last_more_label);
        let export_btn_id = accesskit_button(&initial_tree, "Export").0;
        let export_notice_id = accesskit_label_id(&initial_tree, "Nothing is written until you export.");

        assert!(accesskit_node_rect(&initial_tree, last_more_id).min.y > viewport_h, "expanded export card must begin offscreen below the viewport");

        // 1. From above (card offscreen below), ScrollIntoView on the bottom nested row reveals both card and row.
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, action_req(AkAction::ScrollIntoView, last_more_id));
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
        let settled = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0;
        assert_nested_export_row_visible(&settled, viewport_h, last_more_id, more_id, export_btn_id, last_more_label, "offscreen below -> row 27");

        // 2. Scroll outer chat back to top (card offscreen below while inner list is STILL scrolled to bottom),
        //    then ScrollIntoView on the first nested row (row 8) must scroll the inner list back up and keep both visible.
        let _ = chat_frame(&mut app, &ctx, viewport_h, Some(0.0), vec![]);
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, action_req(AkAction::ScrollIntoView, first_more_id));
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
        let settled_top_row = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0;
        assert_nested_export_row_visible(
            &settled_top_row,
            viewport_h,
            first_more_id,
            more_id,
            export_btn_id,
            first_more_label,
            "offscreen below (inner at bottom) -> row 8",
        );

        // 3. Card is now onscreen with the inner list at row 8; verify row 27's pre-scroll rect lies completely outside
        //    the card (below export-notice), then ScrollIntoView on row 27 must keep the card and row 27 visible.
        let pre_tree = settled_top_row.platform_output.accesskit_update.as_ref().expect("pre-scroll tree");
        let pre_last = accesskit_node_rect(pre_tree, last_more_id);
        let pre_notice = accesskit_node_rect(pre_tree, export_notice_id);
        assert!(pre_last.min.y > pre_notice.max.y, "pre-scroll row 27 {pre_last:?} must lie completely below the export card notice {pre_notice:?}");
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, action_req(AkAction::ScrollIntoView, last_more_id));
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
        let settled_from_onscreen = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0;
        assert_nested_export_row_visible(
            &settled_from_onscreen,
            viewport_h,
            last_more_id,
            more_id,
            export_btn_id,
            last_more_label,
            "onscreen card (inner at top) -> row 27",
        );

        // 4. From below the export card (card offscreen above), ScrollIntoView on a middle row and bottom row reveals each.
        for (target_id, label, ctx_label) in
            [(mid_more_id, mid_more_label, "offscreen above -> row 17"), (last_more_id, last_more_label, "offscreen above -> row 27")]
        {
            let _ = chat_frame(&mut app, &ctx, viewport_h, Some(10_000.0), vec![]);
            let below_tree = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0.platform_output.accesskit_update.expect("below tree");
            assert!(accesskit_node_rect(&below_tree, target_id).max.y < 0.0, "{ctx_label}: export card must lie above the viewport");
            let _ = chat_frame(&mut app, &ctx, viewport_h, None, action_req(AkAction::ScrollIntoView, target_id));
            let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
            let settled_below = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0;
            assert_nested_export_row_visible(&settled_below, viewport_h, target_id, more_id, export_btn_id, label, ctx_label);
        }

        // 5. Subsequent mouse-wheel scrolling away must not snap back.
        let _ = chat_frame(&mut app, &ctx, viewport_h, None, wheel(-viewport_h * 3.0));
        for _ in 0..10 {
            let _ = chat_frame(&mut app, &ctx, viewport_h, None, vec![]);
        }
        let after_wheel = chat_frame(&mut app, &ctx, viewport_h, None, vec![]).0;
        let after_tree = after_wheel.platform_output.accesskit_update.as_ref().expect("after-wheel tree");
        assert!(
            accesskit_node_rect(after_tree, last_more_id).max.y < 0.0,
            "mouse-wheel scrolling away after nested export ScrollIntoView must not snap back"
        );

        // 6. When the export card already fits onscreen at the top of a tall 520pt viewport,
        //    ScrollIntoView on row 27 must still keep the card and row 27 visible.
        let mut full_app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let full_ctx = crate::framework::headless_context();
        full_ctx.enable_accesskit();
        crate::theme::apply(&full_ctx, Tokens::light());
        let full_h = 520.0_f32;
        full_app.chat.entries = vec![
            Entry::Exports { assets, document: Some(1), jobs: None, roots: Vec::new() },
            Entry::Note((0..20).map(|n| format!("Trailing filler line {n}.")).collect::<Vec<_>>().join("\n")),
        ];
        let _ = chat_frame(&mut full_app, &full_ctx, full_h, Some(0.0), vec![]);
        let t0 = chat_frame(&mut full_app, &full_ctx, full_h, Some(0.0), vec![]).0.platform_output.accesskit_update.expect("full collapsed tree");
        let full_more = accesskit_button(&t0, "+20 more").0;
        let _ = chat_frame(&mut full_app, &full_ctx, full_h, Some(0.0), action_req(AkAction::Click, full_more));
        let _ = chat_frame(&mut full_app, &full_ctx, full_h, Some(0.0), vec![]);
        let full_pre = chat_frame(&mut full_app, &full_ctx, full_h, None, vec![]).0;
        let full_pre_tree = full_pre.platform_output.accesskit_update.as_ref().expect("full expanded tree");
        let full_last = accesskit_label_id(full_pre_tree, last_more_label);
        let full_export_btn = accesskit_button(full_pre_tree, "Export").0;
        let full_notice = accesskit_label_id(full_pre_tree, "Nothing is written until you export.");
        let full_list_clip = visible_text_clip_rect(&full_pre, first_more_label).expect("first nested row visible in nested export list");
        assert!(
            full_list_clip.height() > 0.0 && full_list_clip.height() <= 201.0,
            "nested list clip must be bounded by 200pt, got {full_list_clip:?}"
        );
        assert!(
            accesskit_node_rect(full_pre_tree, full_last).min.y > accesskit_node_rect(full_pre_tree, full_notice).max.y,
            "row 27 must lie completely below the 200pt export card before scrolling"
        );
        let _ = chat_frame(&mut full_app, &full_ctx, full_h, None, action_req(AkAction::ScrollIntoView, full_last));
        let _ = chat_frame(&mut full_app, &full_ctx, full_h, None, vec![]);
        let full_settled = chat_frame(&mut full_app, &full_ctx, full_h, None, vec![]).0;
        assert_nested_export_row_visible(&full_settled, full_h, full_last, full_more, full_export_btn, last_more_label, "full 200pt list -> row 27");
    }

    #[test]
    fn virtualized_tool_details_toggle_preserves_node_ids_and_invalidates_height() {
        use egui::accesskit::{Action as AkAction, ActionRequest, TreeId};

        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let payload = (0..12).map(|i| format!("line-{i}: payload value")).collect::<Vec<_>>().join("\n");
        app.chat.entries = vec![
            Entry::Tool {
                title: "get_node".into(),
                step_title: Some(StepTitle::InspectedLayerById(7)),
                label: String::new(),
                summary: "\"Hero\" (100×50)".into(),
                step_summary: Some(StepSummary::Layer { name: "Hero".into(), dims: Some((100, 50)), children: 0 }),
                raw: format!("get_node\n{payload}"),
                state: ToolState::Ok,
                layers: Vec::new(),
            },
            Entry::Assistant("Following reply anchor.".into()),
        ];
        for i in 0..30 {
            app.chat.entries.push(Entry::Assistant(format!("Filler reply {i}.\nSecond filler line {i}.")));
        }

        let mut frame = |height, offset, events| chat_frame(&mut app, &ctx, height, offset, events).0;
        let click = |id| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::Click,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })]
        };

        let _ = frame(600.0, Some(0.0), vec![]);
        let t0 = frame(600.0, Some(0.0), vec![]).platform_output.accesskit_update.expect("collapsed tree");
        let group_id = accesskit_button(&t0, "1 step").0;
        let _ = frame(600.0, Some(0.0), click(group_id));
        let _ = frame(600.0, Some(0.0), vec![]);
        let closed_out = frame(600.0, Some(0.0), vec![]);
        let closed_tree = closed_out.platform_output.accesskit_update.expect("expanded group tree");
        let details_id = accesskit_button(&closed_tree, "Details").0;
        let anchor_id = accesskit_label_id(&closed_tree, "Following reply anchor.");
        let anchor_y_before = accesskit_node_rect(&closed_tree, anchor_id).min.y;

        // Opening Details on-screen must invalidate the cached virtualized height and push the next entry down.
        let _ = frame(600.0, Some(0.0), click(details_id));
        let _ = frame(600.0, Some(0.0), vec![]);
        let open_onscreen = frame(600.0, Some(0.0), vec![]);
        let open_tree = open_onscreen.platform_output.accesskit_update.expect("open details onscreen tree");
        let raw_node_id = |tree: &egui::accesskit::TreeUpdate, expected: &str| {
            tree.nodes
                .iter()
                .find_map(|(id, n)| {
                    (n.role() == egui::accesskit::Role::MultilineTextInput
                        && n.is_read_only()
                        && n.label() == Some("Raw tool details")
                        && n.value() == Some(expected))
                    .then_some(*id)
                })
                .unwrap_or_else(|| panic!("missing read-only Raw tool details node"))
        };
        let expected_raw = format!("get_node\n{payload}");
        let raw_text_id = raw_node_id(&open_tree, &expected_raw);
        let anchor_y_after = accesskit_node_rect(&open_tree, anchor_id).min.y;
        assert!(anchor_y_after > anchor_y_before, "opening Details must grow cached height ({anchor_y_before} -> {anchor_y_after})");

        // Scrolling off-screen keeps exact NodeIds for Details disclosure and Raw tool details.
        let _ = frame(260.0, Some(10_000.0), vec![]);
        let offscreen = frame(260.0, None, vec![]);
        assert!(visible_text_span(&offscreen, "Details").is_none());
        let off_tree = offscreen.platform_output.accesskit_update.expect("offscreen tree");
        assert_eq!(accesskit_button(&off_tree, "Details").0, details_id);
        assert_eq!(raw_node_id(&off_tree, &expected_raw), raw_text_id);

        // Clicking Details off-screen toggles it closed, and scrolling back reflects the collapsed height.
        let _ = frame(260.0, None, click(details_id));
        let off_closed = frame(260.0, None, vec![]).platform_output.accesskit_update.expect("offscreen closed tree");
        assert_eq!(accesskit_button(&off_closed, "Details").1.is_expanded(), Some(false));
        let _ = frame(600.0, Some(0.0), vec![]);
        let back_tree = frame(600.0, Some(0.0), vec![]).platform_output.accesskit_update.expect("back onscreen tree");
        assert_eq!(accesskit_button(&back_tree, "Details").0, details_id);
        let anchor_y_collapsed = accesskit_node_rect(&back_tree, anchor_id).min.y;
        assert!(
            (anchor_y_collapsed - anchor_y_before).abs() < 1.0,
            "closing Details off-screen must restore height ({anchor_y_collapsed} vs {anchor_y_before})"
        );
    }

    #[test]
    fn switching_conversations_bounds_caches_and_collapses_disclosures() {
        use egui::accesskit::{Action as AkAction, ActionRequest, TreeId};

        let dir = std::env::temp_dir().join(format!("figcraft-chat-switch-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.chat.chats_dir = Some(dir.clone());
        app.chat.doc_key = Some("switch-doc".into());

        let make_entries = |tag: &str, extra_md: usize| {
            let mut entries = vec![Entry::Tool {
                title: "get_node".into(),
                step_title: Some(StepTitle::InspectedLayerById(1)),
                label: String::new(),
                summary: format!("{tag} summary"),
                step_summary: Some(StepSummary::Text(format!("{tag} summary"))),
                raw: format!("get_node\n{tag} raw line 1\n{tag} raw line 2"),
                state: ToolState::Ok,
                layers: Vec::new(),
            }];
            for i in 0..extra_md {
                entries.push(Entry::Assistant(format!("## {tag} heading {i}\n\nBody paragraph {i} with **bold** text.")));
            }
            entries
        };

        app.chat.switch_conversation("conv-a".into());
        app.chat.entries = make_entries("conv-a", 11);
        app.chat.save_entries();
        app.chat.switch_conversation("conv-b".into());
        app.chat.entries = make_entries("conv-b", 2);
        app.chat.save_entries();
        let b_len = app.chat.entries.len();

        let frame = |app: &mut FigApp, events: Vec<egui::Event>| {
            app.before_input(&ctx);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(320.0, 900.0))),
                time: Some(ctx.input(|i| i.time) + 1.0 / 60.0),
                events,
                ..Default::default()
            };
            let mut scope = None;
            let mut action = None;
            let mut out = ctx.run_ui(input, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    scope = Some(ui.scope_id());
                    let t = Tokens::get(ui.ctx());
                    app.chat.messages(ui, &t, &mut action);
                });
            });
            out.textures_delta.clear();
            (out, scope.expect("messages scope"))
        };
        let click = |id| {
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                action: AkAction::Click,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })]
        };

        let mut len_after_2 = 0usize;
        let mut last_scope = None;
        for step in 0..8 {
            let target = if step % 2 == 0 { "conv-a" } else { "conv-b" };
            app.chat.switch_conversation(target.into());
            let (out, scope) = frame(&mut app, vec![]);
            last_scope = Some(scope);
            let tree = out.platform_output.accesskit_update.expect("switched tree");
            let group = accesskit_button(&tree, "1 step");
            assert_eq!(group.1.is_expanded(), Some(false), "step {step} ({target}): tool group must start collapsed");
            let group_id = group.0;

            let (out, _) = frame(&mut app, click(group_id));
            let tree = out.platform_output.accesskit_update.expect("after group click");
            let details = accesskit_button(&tree, "Details");
            assert_eq!(details.1.is_expanded(), Some(false), "step {step} ({target}): Details must start collapsed");
            let details_id = details.0;

            let _ = frame(&mut app, click(details_id));
            let _ = frame(&mut app, vec![]);

            if step == 1 {
                len_after_2 = ctx.data(|d| d.len());
            }
        }

        let len_after_8 = ctx.data(|d| d.len());
        assert!(len_after_8 <= len_after_2, "ctx.data must stay bounded across conversation switches ({len_after_2} -> {len_after_8})");
        let scope = last_scope.expect("scope");
        let (heights_len, md_len) = ctx.data(|d| {
            let h = d.get_temp::<ChatHeightCache>(scope.with("chat_entry_heights")).map_or(0, |c| c.heights.len());
            let m = d.get_temp::<ChatMarkdownCache>(scope.with("chat_markdown_cache")).map_or(0, |c| c.parsed.len());
            (h, m)
        });
        assert!(heights_len <= b_len, "height cache holds only active conversation (got {heights_len}, max {b_len})");
        assert!(md_len <= b_len, "markdown cache holds only active conversation (got {md_len}, max {b_len})");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scroll_into_view_on_deeply_scrolled_raw_details_reveals_drawer_in_tall_tool_group() {
        use egui::accesskit::{Action as AkAction, ActionRequest, TreeId};

        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, Tokens::light());

        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        let mut entries = Vec::new();
        for i in 0..13 {
            entries.push(Entry::Tool {
                title: "get_node".into(),
                step_title: Some(StepTitle::InspectedLayerById(i + 1)),
                label: String::new(),
                summary: format!("Earlier step {i} summary text"),
                step_summary: Some(StepSummary::Text(format!("Earlier step {i} summary text"))),
                raw: String::new(),
                state: ToolState::Ok,
                layers: Vec::new(),
            });
        }
        let payload = (0..60).map(|i| format!("raw-line-{i:02}: detail text")).collect::<Vec<_>>().join("\n");
        let expected_raw = format!("get_node\n{payload}");
        let top_line = "raw-line-00: detail text";
        let bottom_line = "raw-line-59: detail text";
        entries.push(Entry::Tool {
            title: "get_node".into(),
            step_title: Some(StepTitle::InspectedLayerById(99)),
            label: String::new(),
            summary: "Final step with long details".into(),
            step_summary: Some(StepSummary::Text("Final step with long details".into())),
            raw: expected_raw.clone(),
            state: ToolState::Ok,
            layers: Vec::new(),
        });
        for i in 0..20 {
            entries.push(Entry::Assistant(format!("Trailing filler {i}.\nSecond filler line {i}.")));
        }
        app.chat.entries = entries;

        let viewport_h = 280.0_f32;
        let mut frame = |offset, events| chat_frame(&mut app, &ctx, viewport_h, offset, events).0;
        let action_req =
            |action, id| vec![egui::Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node: id, data: None })];

        let _ = frame(Some(0.0), vec![]);
        let t0 = frame(Some(0.0), vec![]).platform_output.accesskit_update.expect("collapsed tree");
        let group_id = accesskit_button(&t0, "14 steps").0;
        let _ = frame(Some(0.0), action_req(AkAction::Click, group_id));
        let _ = frame(Some(0.0), vec![]);
        let t1 = frame(Some(0.0), vec![]).platform_output.accesskit_update.expect("expanded group tree");
        let details_id = accesskit_button(&t1, "Details").0;
        let _ = frame(Some(0.0), action_req(AkAction::Click, details_id));
        let _ = frame(Some(0.0), vec![]);
        let t2 = frame(Some(0.0), vec![]).platform_output.accesskit_update.expect("open details tree");
        let raw_id = t2
            .nodes
            .iter()
            .find_map(|(id, n)| {
                (n.role() == egui::accesskit::Role::MultilineTextInput
                    && n.is_read_only()
                    && n.label() == Some("Raw tool details")
                    && n.value() == Some(expected_raw.as_str()))
                .then_some(*id)
            })
            .expect("raw details node");

        // First bring the drawer onscreen and scroll deeply inside the 160-pt nested drawer.
        let _ = frame(None, action_req(AkAction::ScrollIntoView, details_id));
        let _ = frame(None, vec![]);
        let revealed = frame(None, vec![]);
        let drawer_clip = visible_text_clip_rect(&revealed, top_line).expect("top raw line visible after revealing Details");
        let hover_pos = drawer_clip.center();
        let wheel = |dy: f32| {
            vec![
                egui::Event::PointerMoved(hover_pos),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    source: egui::MouseWheelSource::Wheel,
                    delta: vec2(0.0, dy),
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let _ = frame(None, wheel(-1_200.0));
        let scrolled_inner = frame(None, vec![]);
        assert!(visible_text_clip_rect(&scrolled_inner, bottom_line).is_some(), "nested drawer must scroll down to bottom line");
        assert!(visible_text_clip_rect(&scrolled_inner, top_line).is_none(), "top line must be scrolled above the 160pt drawer");

        // Scroll outer chat away to BOTH top (0.0) and bottom (10_000.0), then ScrollIntoView the raw details node.
        for (label, far_offset) in [("top", 0.0_f32), ("bottom", 10_000.0_f32)] {
            let _ = frame(Some(far_offset), vec![]);
            let away = frame(None, vec![]);
            assert!(visible_text_clip_rect(&away, top_line).is_none(), "{label}: top line offscreen before ScrollIntoView");
            let _ = frame(None, action_req(AkAction::ScrollIntoView, raw_id));
            let _ = frame(None, vec![]);
            let settled = frame(None, vec![]);
            let clip = visible_text_clip_rect(&settled, top_line)
                .unwrap_or_else(|| panic!("{label}: ScrollIntoView must reveal top raw line inside viewport"));
            assert!(clip.height() > 0.0 && clip.height() <= 161.0, "{label}: nested raw details clip must be bounded by 160pt, got {clip:?}");
            assert!(clip.min.y >= -0.5 && clip.max.y <= viewport_h + 0.5, "{label}: drawer clip must lie within viewport: {clip:?}");

            // Wheel-scrolling away afterwards must not snap back to the drawer.
            let _ = frame(
                None,
                vec![
                    egui::Event::PointerMoved(pos2(160.0, 20.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        source: egui::MouseWheelSource::Wheel,
                        delta: vec2(0.0, 1_000.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            let _ = frame(None, vec![]);
            let after_scroll = frame(None, vec![]);
            assert!(visible_text_clip_rect(&after_scroll, top_line).is_none(), "{label}: wheel scroll away must not snap back");
        }
    }
}
