//! The Agent tab: the conversation with the agent, filling the left panel.
//!
//! The panel owns the worker thread ([`figcraft_agent::Worker`]); every tool call the model asks
//! for goes to the UI thread through the bridge ([`Chat::take_bridge_calls`]) and runs like a
//! control request, so the agent and an external MCP client behave the same.
//!
//! Connecting is one step: pick a subscription the person already signed in to in its own tool
//! (Claude Code, Codex, OpenCode), or paste an API key; the model list and a sensible model come
//! from the provider. Endpoints, limits and prices stay under Advanced.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use egui::{Align, CornerRadius, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2};
use figcraft_agent::bridge::{self, Bridge};
use figcraft_agent::cli::Status as CliStatus;
use figcraft_agent::config::Reasoning;
use figcraft_agent::{AGENT_NAME, AgentsFile, ApiKind, ChatEvent, PRESETS, Provider, SUBSCRIPTIONS, Usage, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::control::{ControlReply, ControlRequest, RequestGate};
use crate::i18n::{tr, trf};
use crate::restore::Geometry;
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, PAD};
use crate::{FigApp, a11y, icons};

/// One line of the conversation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Entry {
    User(String),
    Assistant(String),
    Tool {
        title: String,
        summary: String,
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
    /// Attach the skill offered at this index for the `/` being typed.
    PickSkill(usize),
    /// Take an attached skill off the next request.
    Unskill(String),
    OpenSkills,
    /// Turn the screenshot check after every answer that changed the canvas on or off.
    ToggleReview,

    RemoveImage(usize),
    PasteImage,
    AttachRender,
    CopyText(String),
    /// Put the last request back in the composer.
    EditLast,
    /// Send the last request again.
    Retry,
    Unqueue(usize),
    OpenChat(String),
    DeleteChat(String),
    /// Move the conversation into a window of its own, or back into the side panel.
    PopOut,
}

struct Approval {
    reason: String,
    name: String,
    args: Value,
    reply: Sender<bool>,
}

/// A tool call's answer on its way back to the agent thread.
type ReplyForward = (Receiver<ControlReply>, Sender<Result<Value, String>>);

/// A model list being fetched: the provider it belongs to and the thread's answer.
/// A model list being fetched: the connection's row, what identified it then (a row removed
/// meanwhile moves the others up), and the answer on its way.
type ModelFetch = (usize, String, Receiver<Result<Vec<String>, String>>);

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
    /// The layers it named (selected and @-named), not the ones selected when it is tried again.
    layers: Vec<LayerRef>,
    /// How many versions it asked for (one for an edit in place), whatever Versions says when it
    /// is tried again.
    variants: u8,
    /// The open document it was sent in (its uid): its images are let go when that document closes.
    doc: Option<u64>,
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

/// The conversation in an OS window of its own.
pub(crate) struct Popped {
    /// The window it was moved out of: it shows the file in front there, and its turns act there.
    pub(crate) home: u64,
    /// Where it opened: the only place and size its viewport asks for, so egui never moves or
    /// resizes it back (as the app's other windows, [`crate::windows::Window`]).
    place: Geometry,
    /// Where it is now, for session restore.
    pub(crate) geo: Geometry,
    /// Asked back into the side panel from another window: it goes back into its own window's
    /// panel, with its conversation, when that window draws next.
    returning: bool,
    /// Asked for in another window or tab while a turn runs: the window it works in once the turn
    /// is over, and the open document it was asked for (by uid). Until then it shows, and takes
    /// requests for, the conversation of the running turn.
    next_home: Option<(u64, Option<u64>)>,
    /// Moved on to the window it was asked for in: it takes the keyboard once it shows that
    /// document's conversation, and not when another tab came to the front meanwhile.
    arriving: Option<Option<u64>>,
}

impl Popped {
    pub(crate) fn new(home: u64, place: Geometry) -> Self {
        Popped { home, place, geo: place, returning: false, next_home: None, arriving: None }
    }
}

/// What the composer holds for one conversation: the draft, its attachments, the layers named
/// with @, the skills picked with / and the instructions that go with it unseen. A queued request
/// is one too, with the layers selected when it was queued among its @-named ones.
#[derive(Default)]
pub(crate) struct Composer {
    pub(crate) draft: String,
    images: Vec<Attachment>,
    pub(crate) mentioned: Vec<(LayerRef, icons::Icon)>,
    skills: Vec<String>,
    hidden: Option<String>,
}

impl From<&str> for Composer {
    /// A request of words alone.
    fn from(text: &str) -> Self {
        Composer { draft: text.to_string(), ..Default::default() }
    }
}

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
    turn_started: Option<std::time::Instant>,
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
    /// The conversation is in an OS window of its own instead of the side panel ([`show_window`]).
    pub(crate) popped: Option<Popped>,
    /// Whether the header offers to move the conversation into a window of its own (`false`) or
    /// back into the side panel (`true`); `None` where the build has one window. Set as it draws.
    pop: Option<bool>,
    pub(crate) document: Option<u64>,
    /// The conversation on screen belongs to this file (a slug of its path or name).
    pub(crate) doc_key: Option<String>,
    /// Where earlier versions kept the chats of the branch or online file on screen (by its name,
    /// shared with any file of that name): listed in its history for the person to pick, never
    /// attached by itself.
    legacy_key: Option<String>,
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
    /// The open document `selection` and `excluded` are of (its uid): another file's layers with
    /// the same ids are another selection.
    selection_doc: Option<u64>,
    /// When quitting stops waiting for the agent ([`settle`]), once the app has begun to close.
    settle_by: Option<std::time::Instant>,
    /// Selected layers the person took off the next request; forgotten when the selection changes.
    excluded: Vec<u64>,
    /// Images going with the next request.
    pub images: Vec<Attachment>,
    /// A rename from content waiting for the model's names ([`crate::rename_layers`]).
    pub(crate) rename_job: Option<crate::rename_layers::Job>,
    /// Requests typed while the agent was working, each with what went with it, sent in turn when
    /// it finishes.
    pub(crate) queue: Vec<Composer>,
    /// Queued requests of other conversations (by conversation key), kept until that conversation
    /// is on screen again, with whether its last turn failed and the open document they were typed
    /// in (its uid): they go when that document closes.
    parked: std::collections::HashMap<String, (Vec<Composer>, bool, Option<u64>)>,
    /// What the composer held for each open document while another one's conversation shows (by
    /// the document's uid): a draft never goes to a file it wasn't typed for.
    composers: std::collections::HashMap<u64, Composer>,
    /// The open document whose conversation is on screen (its uid): unlike `doc_key`, it stays
    /// when the file is saved under a new name and differs between two unsaved files.
    live_doc: Option<u64>,
    /// Quick actions asked for in an open document (by uid) while another one's turn ran, sent once
    /// its conversation is on screen.
    waiting: std::collections::HashMap<u64, Vec<Composer>>,
    /// The file each open document (by uid) last showed its conversation for (`doc_key`): one
    /// saved under a new name since takes that conversation along.
    doc_keys: std::collections::HashMap<u64, String>,
    /// The last turn ended in an error: queued requests wait for the person.
    pub(crate) turn_failed: bool,
    /// New chat was asked for while a turn was running: it opens once that turn is over.
    pending_new_chat: bool,
    /// The last request sent in each conversation (by key), for Try again there.
    last_sent: std::collections::HashMap<String, SentRequest>,
    /// When a panel or window last drew the conversation ([`background`] takes over without one).
    drawn: Option<std::time::Instant>,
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
    /// The document's conversations, listed when the history menu opens.
    pub(crate) past: Vec<PastChat>,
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

    /// The chat's window waits for the running turn to move on to another window's file: its
    /// composer takes nothing meanwhile, for one file or the other.
    fn handing_over(&self) -> bool {
        self.popped.as_ref().is_some_and(|p| p.next_home.is_some())
    }

    /// The latest request of the conversation on screen as it was sent (its images, skills and
    /// layers), for Try again: known only in the run that sent it.
    fn replayable(&self) -> Option<&SentRequest> {
        let last = self.entries.iter().rev().find_map(|e| if let Entry::User(t) = e { Some(t) } else { None })?;
        self.last_sent.get(&self.conv().unwrap_or_default()).filter(|r| &r.text == last)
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
                let title =
                    if name == "run_command" { args.get("command").and_then(Value::as_str).unwrap_or(name.as_str()).to_string() } else { name };
                // An empty answer placeholder before the first tool is not a message.
                if matches!(self.entries.last(), Some(Entry::Assistant(t)) if t.trim().is_empty()) {
                    self.entries.pop();
                }
                self.entries.push(Entry::Tool { title, summary: String::new(), state: ToolState::Running, layers: Vec::new() });
            }
            ChatEvent::ToolEnd { ok, title, text, .. } => {
                let state = if ok { ToolState::Ok } else { ToolState::Failed };
                let running = self.entries.iter().rposition(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
                if let Some(i) = running
                    && let Some(Entry::Tool { state: s, summary, title: t, .. }) = self.entries.get_mut(i)
                {
                    *s = state;
                    *summary = text;
                    if !title.is_empty() {
                        *t = title;
                    }
                    self.last_ended = Some(i);
                } else {
                    self.entries.push(Entry::Tool { title, summary: text, state, layers: Vec::new() });
                    self.last_ended = Some(self.entries.len() - 1);
                }
            }
            ChatEvent::Permission { id: _, name, args, reason, reply } => {
                self.approvals.push(Approval { reason, name, args, reply });
            }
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
        if let Some(path) = self.context_path() {
            let _ = worker.set_history(Some(path));
        }
        self.worker = Some(worker);
        self.share_skills();
        true
    }

    fn clear_conversation(&mut self) {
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
            match self.pending[i].0.try_recv() {
                Ok(reply) => {
                    let (_, out) = self.pending.remove(i);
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
    /// control channel, so window routing, screenshots and automation roots apply.
    pub(crate) fn take_bridge_calls(&mut self, roots: Option<Arc<figcraft_engine::file_access::Roots>>) -> Vec<ControlRequest> {
        let mut requests = Vec::new();
        let Some(bridge) = &self.bridge else { return requests };
        while let Ok(call) = bridge.calls.try_recv() {
            let (tx, rx) = channel();
            self.pending.push((rx, call.reply));
            let mut params = call.params;
            if let Some(window) = self.window {
                params["window"] = json!(window);
            }
            if let Some(document) = self.document
                && matches!(call.method.as_str(), "engine.execute" | "document.inspect" | "node.get" | "ui.render")
            {
                params["document"] = json!(document);
            }
            requests.push(ControlRequest { id: json!(0), method: call.method, params, reply: tx, state: RequestGate::new(), roots: roots.clone() });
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
        // An earlier chat that can't be copied leaves the one on screen as it is, and says why.
        let key = match self.adopt_legacy(key) {
            Ok(key) => key,
            Err(e) => {
                self.error = Some(trf("Can't open that earlier chat: {error}", &[("error", &e)]));
                return;
            }
        };
        self.park_queue();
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
            // The current one may be the chat it had under the name it was saved from, and a branch
            // or online file's may be one an earlier version kept by its name.
            let of = |doc: &str| {
                key == doc || key.strip_prefix(doc).and_then(|r| r.strip_prefix('-')).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))
            };
            let ours = of(&doc) || current.as_deref() == Some(key) || self.legacy_key.as_deref().is_some_and(of);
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

    /// Whether `key` is a chat an earlier version kept by this file's name
    /// ([`Chat::list_conversations`]), not one of the file's own.
    fn is_legacy(&self, key: &str) -> bool {
        let of =
            |doc: &str| key == doc || key.strip_prefix(doc).and_then(|r| r.strip_prefix('-')).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()));
        self.legacy_key.as_deref().is_some_and(of) && !self.doc_key.as_deref().is_some_and(of)
    }

    /// The conversation to show for `key`: a chat kept by this file's name, which another file of
    /// that name may pick too, is copied into a conversation of this file's own first (its model
    /// context forked, so the two never resume one command-line conversation), and the original
    /// stays for the others. Why not, when its history can't be copied.
    fn adopt_legacy(&self, key: String) -> Result<String, String> {
        let (Some(dir), Some(doc)) = (self.chats_dir.clone(), self.doc_key.clone()) else { return Ok(key) };
        if !self.is_legacy(&key) {
            return Ok(key);
        }
        let to = self.fresh_conversation(&doc);
        let path = |k: &str, ext: &str| dir.join(format!("{k}.{ext}"));
        std::fs::copy(path(&key, "ui.json"), path(&to, "ui.json")).map_err(|e| e.to_string())?;
        let said = conversation_so_far(&self.load_entries_of(&key));
        if let Err(e) = figcraft_agent::session::fork_history(&path(&key, "context.json"), &path(&to, "context.json"), said, self.cli_kind()) {
            log::debug!("no model context to copy for {to}: {e}");
        }
        Ok(to)
    }

    /// The command-line agent the chat works with now, if it is one.
    fn cli_kind(&self) -> Option<ApiKind> {
        self.agents.providers.get(self.agents.active).map(|p| p.kind).filter(|k| k.is_cli())
    }

    /// Forget conversation `key` of this document (never one kept by its name, which other files
    /// may have).
    pub(crate) fn delete_conversation(&mut self, key: &str) {
        if self.is_legacy(key) {
            return;
        }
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
        self.last_sent.remove(key);
        self.past.retain(|p| p.key != key);
    }

    /// The file the panel's conversation is kept in for the document on screen.
    fn entries_path(&self, key: &str) -> Option<PathBuf> {
        let dir = self.chats_dir.as_ref()?;
        Some(dir.join(format!("{key}.ui.json")))
    }

    /// Show the conversation of the document now in front (a tab switch, a new file), `uid` being
    /// that open document's. A running turn keeps the conversation it started with. The same
    /// document saved under a new name keeps its conversation.
    fn sync_document(&mut self, key: Option<String>, uid: Option<u64>) {
        if let (Some(d), Some(k)) = (uid, key.as_deref()) {
            self.track(d, k);
        }
        if self.running {
            return;
        }
        // The same file closed and opened again is another open document: what was left unsent in
        // the one that closed (its queue, its composer) never goes from this one.
        if self.doc_key != key || (self.live_doc.is_some() && uid.is_some() && self.live_doc != uid) {
            self.show_document(key.clone(), uid);
        }
        self.live_doc = uid;
        // Quick actions asked for in this document while another one's turn ran.
        if let Some(waiting) = uid.and_then(|d| self.waiting.remove(&d)) {
            self.queue.extend(waiting);
        }
    }

    /// Open document `uid` is the file keyed `key` now: one saved under a new name since its
    /// conversation last showed takes that conversation along ([`Chat::renamed`]).
    fn track(&mut self, uid: u64, key: &str) {
        match self.doc_keys.get(&uid) {
            Some(was) if was != key => {
                let was = was.clone();
                self.renamed(uid, &was, key);
            }
            Some(_) => {}
            None => {
                self.doc_keys.insert(uid, key.to_string());
            }
        }
    }

    /// Open document `uid` was saved under a new name: file `was` is `doc` now. Its conversation
    /// goes on under storage of its own for `doc`, kept at once whether it is on screen or waiting:
    /// its history, the model's context (handed over by the agent after the turns before it), its
    /// queue and its composer. The file under the old name keeps its own copy, and a chat `doc` had
    /// before stays in its history list.
    fn renamed(&mut self, uid: u64, was: &str, doc: &str) {
        self.doc_keys.insert(uid, doc.to_string());
        let on_screen = self.live_doc == Some(uid) && self.doc_key.as_deref() == Some(was);
        let from =
            if on_screen { self.conv().unwrap_or_else(|| was.to_string()) } else { self.newer_conversation(was).unwrap_or_else(|| was.to_string()) };
        // A file with no chat yet has nothing to take along.
        let kept =
            self.chats_dir.as_ref().is_some_and(|dir| ["ui.json", "context.json"].iter().any(|ext| dir.join(format!("{from}.{ext}")).exists()));
        if !on_screen && !kept && !self.parked.contains_key(&from) {
            return;
        }
        let to = self.fresh_conversation(doc);
        if let Some(request) = self.last_sent.get(&from).cloned() {
            self.last_sent.insert(to.clone(), request);
        }
        let ext = |dir: &PathBuf, key: &str, ext: &str| dir.join(format!("{key}.{ext}"));
        if on_screen {
            // The file under the old name keeps the conversation as it stands, then it goes on here.
            self.save_entries();
            self.doc_key = Some(doc.to_string());
            self.conv_key = (to != doc).then(|| to.clone());
            self.save_entries();
            // The copy's new command-line conversation has heard only what was said: the design
            // system, skills and pages go with its next request again.
            self.design_sent = None;
            self.catalog_sent = None;
            self.pages_sent = None;
        } else {
            if let Some(dir) = &self.chats_dir {
                let _ = std::fs::copy(ext(dir, &from, "ui.json"), ext(dir, &to, "ui.json"));
            }
            if let Some(queued) = self.parked.remove(&from) {
                self.parked.insert(to.clone(), queued);
            }
        }
        if let Some(dir) = self.chats_dir.clone() {
            let (old, new) = (ext(&dir, &from, "context.json"), ext(&dir, &to, "context.json"));
            // The copy's command-line agent conversation is a new one told what was said: the two
            // files never resume the same one. A running turn's answer is not in yet: the agent
            // adds it after the request.
            let said = if on_screen {
                let upto = match self.entries.iter().rposition(|e| matches!(e, Entry::User(_))) {
                    Some(last) if self.running => last + 1,
                    _ => self.entries.len(),
                };
                conversation_so_far(&self.entries[..upto])
            } else {
                conversation_so_far(&self.load_entries_of(&from))
            };
            // What the agent wrote after the last finished turn is copied at once, so the new name
            // has it even if the app closes before a turn running now ends. One waiting was
            // written when it was put aside, before any turn sent since.
            if let Err(e) = figcraft_agent::session::fork_history(&old, &new, said.clone(), self.cli_kind()) {
                log::debug!("no model context to copy for {to}: {e}");
            }
            // The agent holds the conversation on screen: it hands it over as it stands after the
            // turn running now, adding that turn's answer to what the copy is told.
            if let Some(w) = self.worker.as_ref().filter(|_| on_screen) {
                let _ = w.move_history(new, said, self.running);
            }
            let _ = figcraft_agent::config::write_private(&dir.join(format!("{doc}.current")), to.as_bytes());
        }
    }

    /// A conversation key for file `doc` that holds nothing yet: its own key, or a newer one when
    /// it has chats already.
    fn fresh_conversation(&self, doc: &str) -> String {
        let used = self
            .chats_dir
            .as_ref()
            .is_some_and(|dir| ["ui.json", "context.json", "current"].iter().any(|ext| dir.join(format!("{doc}.{ext}")).exists()));
        if !used {
            return doc.to_string();
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        format!("{doc}-{stamp}")
    }

    /// Show the conversation of another document, `uid` being that open document's: the one on
    /// screen keeps its queue and composer until it shows again.
    fn show_document(&mut self, key: Option<String>, uid: Option<u64>) {
        self.save_entries();
        self.park_queue();
        self.park_composer();
        self.doc_key = key;
        self.live_doc = uid;
        // The document may have moved on to a newer conversation.
        self.conv_key = self.doc_key.as_deref().and_then(|doc| self.newer_conversation(doc));
        self.entries = self.load_entries();
        self.unpark_queue();
        self.approvals.clear();
        self.reset_turn();
        self.design_sent = None;
        self.catalog_sent = None;
        self.pages_sent = None;
        self.unpark_composer();
        if let Some(w) = &self.worker {
            let _ = w.set_history(self.context_path());
        }
    }

    /// The conversation document `doc` moved on to, when it is not the document's first one.
    fn newer_conversation(&self, doc: &str) -> Option<String> {
        let path = self.chats_dir.as_ref()?.join(format!("{doc}.current"));
        let k = std::fs::read_to_string(path).ok()?.trim().to_string();
        (!k.is_empty() && k != doc && !k.contains(['/', '\\', '.'])).then_some(k)
    }

    /// Queue `request` for open document `doc` while another one's turn runs: it goes once that
    /// document's conversation is on screen again (even under a new name), never into the running
    /// one.
    fn queue_for(&mut self, doc: u64, request: Composer) {
        self.waiting.entry(doc).or_default().push(request);
    }

    /// What the composer holds, leaving it empty.
    fn take_composer(&mut self) -> Composer {
        Composer {
            draft: std::mem::take(&mut self.draft),
            images: std::mem::take(&mut self.images),
            mentioned: std::mem::take(&mut self.mentioned),
            skills: std::mem::take(&mut self.picked_skills),
            hidden: self.hidden.take(),
        }
    }

    /// `request` with the layers selected now (those not taken off it) among its @-named ones, so
    /// it goes later with the selection it was asked about.
    fn with_selection(&self, mut request: Composer) -> Composer {
        for (l, icon) in self.selection.iter().filter(|(l, _)| !self.excluded.contains(&l.id)) {
            if !request.mentioned.iter().any(|(m, _)| m.id == l.id) {
                request.mentioned.push((l.clone(), *icon));
            }
        }
        request
    }

    /// Put `c` back in the composer.
    fn put_composer(&mut self, c: Composer) {
        (self.draft, self.images, self.mentioned, self.picked_skills, self.hidden) = (c.draft, c.images, c.mentioned, c.skills, c.hidden);
    }

    /// The composer of the document on screen waits for it while another one's conversation
    /// shows. With no document's conversation on screen yet (what was typed before the first one
    /// loaded), it stays.
    fn park_composer(&mut self) {
        let Some(doc) = self.live_doc else { return };
        let composer = self.take_composer();
        let empty = composer.draft.is_empty() && composer.images.is_empty() && composer.mentioned.is_empty() && composer.skills.is_empty();
        if !empty || composer.hidden.is_some() {
            self.composers.insert(doc, composer);
        }
    }

    /// The composer as it was left for the document now on screen (empty for one that had none).
    fn unpark_composer(&mut self) {
        if let Some(c) = self.live_doc.and_then(|doc| self.composers.remove(&doc)) {
            self.put_composer(c);
        }
    }

    /// Requests queued in the conversation on screen wait for it, not for the next one shown.
    fn park_queue(&mut self) {
        if let Some(conv) = self.conv()
            && !self.queue.is_empty()
        {
            self.parked.insert(conv, (std::mem::take(&mut self.queue), self.turn_failed, self.live_doc));
        }
        self.queue.clear();
    }

    /// The requests that waited for the conversation now on screen, when typed in the open document
    /// now on screen: another one's (the file closed and opened again) stay until it closes.
    fn unpark_queue(&mut self) {
        let conv = self.conv().filter(|c| self.parked.get(c).is_some_and(|(_, _, uid)| uid.is_none() || *uid == self.live_doc));
        (self.queue, self.turn_failed, _) = conv.and_then(|c| self.parked.remove(&c)).unwrap_or_default();
    }

    /// Keep the conversation on disk (the last 200 lines), beside the agent's own context.
    pub fn save_entries(&self) {
        let Some(key) = self.conv() else { return };
        let Some(path) = self.entries_path(&key) else { return };
        let start = self.entries.len().saturating_sub(200);
        let file = EntriesFile { version: 1, entries: self.entries[start..].to_vec() };
        if let Ok(bytes) = serde_json::to_vec(&file) {
            let _ = figcraft_agent::config::write_private(&path, &bytes);
        }
    }

    pub(crate) fn load_entries(&self) -> Vec<Entry> {
        self.conv().map(|k| self.load_entries_of(&k)).unwrap_or_default()
    }

    /// The saved history of conversation `key`.
    fn load_entries_of(&self, key: &str) -> Vec<Entry> {
        let Some(path) = self.entries_path(key) else { return Vec::new() };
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
            let tokens = (self.usage.input + self.usage.output).saturating_sub(self.usage_before.input + self.usage_before.output);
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
                    ui.label(RichText::new(e.as_str()).font(regular(10.5)).color(t.danger));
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
                if ui.button(tr("New skill")).clicked() {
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
                ui.label(
                    RichText::new(tr("A built-in skill. Make a copy to change it; your copy replaces it."))
                        .font(regular(10.5))
                        .color(t.text_secondary),
                );
                ui.add_space(6.0);
            }
            ui.label(RichText::new(tr("Name")).font(regular(10.5)).color(t.text_secondary));
            let r = ui.add_enabled(editable, egui::TextEdit::singleline(&mut draft.name).desired_width(f32::INFINITY));
            a11y::label(&r, tr("Name"));
            ui.add_space(6.0);
            ui.label(RichText::new(tr("When to use it")).font(regular(10.5)).color(t.text_secondary));
            let r = ui.add_enabled(
                editable,
                egui::TextEdit::singleline(&mut draft.description)
                    .hint_text(tr("One line: the agent reads it to decide"))
                    .desired_width(f32::INFINITY),
            );
            a11y::label(&r, tr("When to use it"));
            ui.add_space(6.0);
            ui.label(RichText::new(tr("Instructions")).font(regular(10.5)).color(t.text_secondary));
            let r = ui.add_enabled(
                editable,
                egui::TextEdit::multiline(&mut draft.body).font(egui::FontId::monospace(10.5)).desired_rows(14).desired_width(f32::INFINITY),
            );
            a11y::label(&r, tr("Instructions"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if editable {
                    save = ui.add_enabled(!draft.name.trim().is_empty(), egui::Button::new(tr("Save"))).clicked();
                    if draft.file.is_some() {
                        delete = ui.button(tr("Delete")).clicked();
                    }
                } else {
                    copy = ui.button(tr("Make a copy to edit")).clicked();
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
    /// made in this run, on the document in front, with nothing done since.
    pub(crate) fn can_undo(&self, i: usize) -> bool {
        let last = self.entries.iter().rposition(|e| matches!(e, Entry::Changes { .. }));
        match self.entries.get(i) {
            Some(Entry::Changes { steps, depth, undone: false, live: true, .. }) => {
                !self.running
                    && last == Some(i)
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

    /// Whether the undone changes at entry `i` can come back: nothing was done since the undo.
    fn can_redo(&self, i: usize) -> bool {
        match self.entries.get(i) {
            Some(Entry::Changes { steps, depth, undone: true, live: true, .. }) => {
                !self.running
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
        let decoded = match image::load_from_memory(bytes) {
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
        self.images.push(Attachment { name, image: figcraft_agent::neutral::Image { mime: "image/png".into(), data }, thumb: Some(thumb) });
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
            let found: Vec<(ApiKind, CliStatus)> = SUBSCRIPTIONS.iter().map(|s| (s.kind, figcraft_agent::cli::status(s.kind))).collect();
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
            let result = figcraft_agent::list_models(&provider).map(|models| {
                provider.model = figcraft_agent::pick_model(prefer, &models).unwrap_or_default();
                provider.models = models;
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
            Ok(Ok(models)) => {
                // Only to the connection that asked: a row removed meanwhile moved the others.
                if let Some(p) = self.agents.providers.get_mut(index).filter(|p| fetch_identity(p) == *identity) {
                    p.models = models;
                }
                self.fetching = None;
                self.save();
            }
            Ok(Err(e)) => {
                self.error = Some(e);
                self.fetching = None;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => self.fetching = None,
        }
    }

    fn fetch_models(&mut self, ctx: &egui::Context) {
        let Some(p) = self.agents.active().cloned() else { return };
        let index = self.agents.active;
        let identity = fetch_identity(&p);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(figcraft_agent::list_models(&p));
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
                // At the end, where the build can open another window.
                if let Some(windowed) = self.pop {
                    let (icon, name) = if windowed {
                        (icons::Icon::PopIn, tr("Return chat to the side panel"))
                    } else {
                        (icons::Icon::PopOut, tr("Open chat in a new window"))
                    };
                    if icon_button(ui, icon, name) {
                        *action = Some(Action::PopOut);
                    }
                }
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
                        ui.label(RichText::new(tr("No earlier chats for this file")).font(regular(10.5)).color(t.text_secondary));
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
                        ui.separator();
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
            heading(
                ui,
                t,
                tr("What should we design?"),
                tr("The agent works on this canvas: describe a screen, or select layers and ask for a change."),
            );
            ui.add_space(6.0);
            for s in SUGGESTIONS {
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
                        *action = Some(Action::SendText(label.to_string()));
                    }
                });
                ui.add_space(6.0);
            }
        });
    }

    fn messages(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        let last_user = self.entries.iter().rposition(|e| matches!(e, Entry::User(_)));
        let mut i = 0;
        while i < self.entries.len() {
            match &self.entries[i] {
                Entry::Tool { .. } => {
                    // Consecutive tool calls read as one line of work, opened on demand.
                    let end = self.entries[i..].iter().position(|e| !matches!(e, Entry::Tool { .. })).map_or(self.entries.len(), |n| i + n);
                    if let Some(layers) = tool_group(ui, t, i, &self.entries[i..end]) {
                        *action = Some(Action::ShowLayers(layers));
                    }
                    i = end;
                    continue;
                }
                Entry::User(text) => {
                    user_bubble(ui, t, text);
                    if Some(i) == last_user && !self.running {
                        inset(ui, |ui| {
                            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                if quiet_button(ui, t, tr("Edit"), tr("Put this request back in the box to change it")) {
                                    *action = Some(Action::EditLast);
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
                Entry::Refs { layers, images, skills } => {
                    if let Some(id) = refs_row(ui, t, layers, images, skills) {
                        *action = Some(Action::SelectLayer(id));
                    }
                }
                Entry::Assistant(text) => {
                    if !text.trim().is_empty() {
                        if let Some(code) = assistant_text(ui, t, text) {
                            *action = Some(Action::CopyText(code));
                        }
                        let streaming = self.running && i + 1 == self.entries.len();
                        if !streaming {
                            inset(ui, |ui| {
                                if quiet_button(ui, t, tr("Copy"), tr("Copy this answer")) {
                                    *action = Some(Action::CopyText(text.clone()));
                                }
                            });
                            ui.add_space(6.0);
                        }
                    }
                }
                Entry::Note(text) => note(ui, t, text),
                Entry::Stats { secs, tokens } => {
                    inset(ui, |ui| {
                        let text = stats_line(*secs, *tokens);
                        let resp = ui.label(RichText::new(&text).font(regular(9.5)).color(t.text_tertiary));
                        a11y::label(&resp, &text);
                    });
                    ui.add_space(6.0);
                }
                entry @ Entry::Changes { .. } => {
                    if let Some(a) = changes_row(ui, t, entry, self.can_undo(i), self.can_redo(i), i) {
                        *action = Some(a);
                    }
                }
                // Try again repeats the latest request as it went: only the failure that ended it
                // offers it, and only while that request is still known whole (not after a restart,
                // which keeps no images).
                Entry::Error(text) => match error_card(ui, t, text, last_user.is_some_and(|u| u < i) && !self.running && self.replayable().is_some())
                {
                    Some(true) => *action = Some(Action::Retry),
                    Some(false) => *action = Some(Action::OpenSettings),
                    None => {}
                },
            }
            i += 1;
        }
        for (i, a) in self.approvals.iter().enumerate() {
            approval_ui(ui, t, i, a, action);
        }
        if self.running {
            inset(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let resp = ui.label(RichText::new(tr("Working…")).font(regular(11.0)).color(t.text_secondary));
                    a11y::status(&resp, tr("Working…"), tr("The agent is working on the canvas"));
                });
            });
        }
    }

    fn composer(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        ui.add_space(6.0);
        if let Some(e) = &self.error {
            inset(ui, |ui| {
                ui.label(RichText::new(e.as_str()).font(regular(10.5)).color(t.danger));
            });
            ui.add_space(4.0);
        }
        for (i, q) in self.queue.iter().enumerate() {
            inset(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr("Queued")).font(semibold(10.0)).color(t.text_secondary));
                    let shown = widgets::elide_font(ui, &q.draft, (ui.available_width() - 30.0).max(40.0), regular(10.5));
                    ui.label(RichText::new(shown).font(regular(10.5)).color(t.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_x(ui, t, &trf("Remove queued request: {text}", &[("text", &q.draft)])) {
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
                                ui.label(RichText::new(more).font(regular(10.0)).color(t.text_secondary));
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
                    // Requests for what is selected, and for an attached screenshot.
                    if self.ready() && !self.running && self.draft.trim().is_empty() {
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
                    // The tone dial for selected text, beside the Rewrite request. It shows without
                    // a model too, to say what it needs.
                    if self.sel_kind == SelKind::Text && !layers.is_empty() && self.images.is_empty() && !self.running && self.draft.trim().is_empty() {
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
                    let hint = if self.handing_over() {
                        tr("This chat moves to the window you asked from when the agent finishes")
                    } else if self.ready() {
                        tr("Describe what to design… @ names a layer, / adds a skill")
                    } else {
                        tr("Connect a model to start")
                    };
                    let response = ui.add_enabled(
                        self.ready() && !self.handing_over(),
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
                            ui.separator();
                            let check = check_mark(self.agents.review, tr("Always check with a screenshot"));
                            let resp = ui.add(egui::Button::new(check).frame(false));
                            a11y::toggle(&resp, tr("Always check with a screenshot"), self.agents.review);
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
                        self.model_chip(ui, t, action);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            // While the agent works, Enter queues the request; the button stops it.
                            let can_send = self.running || (!self.draft.trim().is_empty() && self.ready());
                            if send_button(ui, t, self.running, can_send) {
                                *action = Some(if self.running { Action::Stop } else { Action::Send });
                            }
                            ui.add_space(2.0);
                            let v = self.agents.variants.clamp(1, 3);
                            let resp = pill(ui, t, &format!("×{v}"), v > 1);
                            a11y::button(&resp, &trf("Versions: {count}", &[("count", &v)]));
                            if resp.on_hover_text(tr("How many versions of the design to build")).clicked() {
                                *action = Some(Action::CycleVariants);
                            }
                            let (label, hint) = if self.auto {
                                (tr("Auto"), tr("Everything runs without asking"))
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
        if self.usage.input + self.usage.output > 0 {
            inset(ui, |ui| {
                ui.add_space(2.0);
                ui.label(RichText::new(self.usage_line()).font(regular(9.5)).color(t.text_tertiary));
            });
        }
        ui.add_space(8.0);
    }

    /// The connection and model in use; its menu switches either.
    fn model_chip(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        let Some(p) = self.agents.active().filter(|p| p.ready()) else {
            let resp = pill(ui, t, tr("Connect a model"), false);
            a11y::named_button(&resp, tr("Connect a model"));
            if resp.clicked() {
                *action = Some(Action::OpenSettings);
            }
            return;
        };
        // The chip names the model; a subscription on its default model names the program.
        let text = if p.model.is_empty() { p.name.clone() } else { p.model.clone() };
        let full = if p.model.is_empty() { format!("{} · {}", p.name, tr(p.model_label())) } else { format!("{} · {}", p.name, p.model) };
        let max = (ui.available_width() - 100.0).max(60.0);
        let shown = widgets::elide_font(ui, &text, max - 18.0, regular(10.5));
        let resp = pill(ui, t, &format!("{shown} ▾"), false);
        a11y::menu_button(&resp, &trf("Model: {model}", &[("model", &full)]), a11y::menu_open(&resp));
        let resp = resp.on_hover_text(&full);
        let models = p.models.clone();
        let current = p.model.clone();
        let cli = p.kind.is_cli();
        let others: Vec<(usize, String)> = self
            .agents
            .providers
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != self.agents.active)
            .map(|(i, p)| (i, format!("{} · {}", p.name, if p.model.is_empty() { tr(p.model_label()) } else { p.model.as_str() })))
            .collect();
        crate::right::menu_popup(&resp).show(|ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                if cli && crate::right::menu_item(ui, &check_mark(current.is_empty(), tr("Default model")), "") {
                    *action = Some(Action::UseModel(String::new()));
                    ui.close();
                }
                for m in &models {
                    if crate::right::menu_item(ui, &check_mark(*m == current, m), "") {
                        *action = Some(Action::UseModel(m.clone()));
                        ui.close();
                    }
                }
                if !others.is_empty() {
                    ui.separator();
                    for (i, label) in &others {
                        if crate::right::menu_item(ui, label, "") {
                            *action = Some(Action::Use(*i));
                            ui.close();
                        }
                    }
                }
                ui.separator();
                if crate::right::menu_item(ui, tr("Manage connections…"), "") {
                    *action = Some(Action::OpenSettings);
                    ui.close();
                }
            });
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
                        ui.label(RichText::new(s.name).font(semibold(12.0)).color(t.text));
                        ui.label(RichText::new(tr(s.blurb)).font(regular(10.5)).color(t.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| match (&status, is_active) {
                        (_, true) => {
                            ui.label(RichText::new(format!("✓ {}", tr("In use"))).font(semibold(10.5)).color(t.success));
                        }
                        (Some(CliStatus::Ready(_)), false) => {
                            if primary_button(ui, t, tr("Connect")) {
                                *action = Some(Action::ConnectCli(s.kind));
                            }
                        }
                        (None, _) => {
                            ui.spinner();
                        }
                        _ => {
                            if ui.small_button(tr("Check again")).clicked() {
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
                        ui.label(RichText::new(preset.name).font(semibold(12.0)).color(t.text));
                        ui.label(RichText::new(tr(preset.blurb)).font(regular(10.5)).color(t.text_secondary));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if is_active && !open {
                            ui.label(RichText::new(format!("✓ {}", tr("In use"))).font(semibold(10.5)).color(t.success));
                        } else if !open && !preset.needs_key() {
                            if trying {
                                ui.spinner();
                            } else if primary_button(ui, t, tr("Connect")) {
                                *action = Some(Action::ConnectKey(i));
                            }
                        } else if !open {
                            ui.label(RichText::new("›").font(semibold(14.0)).color(t.text_tertiary));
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
                            let resp =
                                ui.add(egui::Button::new(RichText::new(tr("Get a key")).font(regular(10.5)).color(t.accent_text)).frame(false));
                            a11y::link(&resp, tr("Get a key"));
                            if resp.clicked() {
                                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if trying {
                                ui.spinner();
                                ui.label(RichText::new(tr("Checking…")).font(regular(10.5)).color(t.text_secondary));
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
                ui.label(RichText::new(e.as_str()).font(regular(10.5)).color(t.danger));
            });
        }
    }

    /// Settings of the active connection most people never need.
    fn advanced_ui(&mut self, ui: &mut Ui, t: &Tokens, action: &mut Option<Action>) {
        inset(ui, |ui| {
            let label = format!("{} {}", if self.advanced { "▾" } else { "▸" }, tr("Advanced"));
            let resp = ui.add(egui::Button::new(RichText::new(label).font(regular(10.5)).color(t.text_secondary)).frame(false));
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
                ui.label(RichText::new(text).font(regular(10.0)).color(t.text_secondary));
            });
        };
        if !p.kind.is_cli() {
            field_label(ui, tr("Endpoint"));
            inset(ui, |ui| {
                if let Some(v) = widgets::text_field(ui, ui.scope_id().with("agent-url"), &p.base_url, width, "https://…") {
                    p.base_url = v.trim().trim_end_matches('/').to_string();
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
            if ui.small_button(tr("Refresh the model list")).clicked() {
                *action = Some(Action::FetchModels);
            }
        });
        if !p.kind.is_cli() {
            field_label(ui, tr("Reasoning"));
            inset(ui, |ui| {
                let current = tr(p.reasoning.label()).to_string();
                let choices: Vec<String> = Reasoning::CHOICES.iter().map(|r| tr(r.label()).to_string()).collect();
                if let Some(v) = widgets::combo_field(ui, ui.scope_id().with("agent-reasoning"), &current, width, &choices) {
                    p.reasoning = Reasoning::CHOICES.iter().copied().find(|r| tr(r.label()) == v).unwrap_or_default();
                    save = true;
                }
            });
            inset(ui, |ui| {
                if ui.checkbox(&mut p.vision, tr("The model reads images")).changed() {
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
            if ui.checkbox(&mut self.agents.review, tr("Look at the canvas after each change")).changed() {
                save = true;
            }
        });
        if save {
            self.push_provider();
        }
    }
}

// ---- Pieces --------------------------------------------------------------------------------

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
        ui.label(RichText::new(title).font(semibold(15.0)).color(t.text));
        ui.add_space(2.0);
        ui.label(RichText::new(sub).font(regular(11.0)).color(t.text_secondary));
    });
    ui.add_space(12.0);
}

fn section(ui: &mut Ui, t: &Tokens, title: &str) {
    inset(ui, |ui| {
        ui.label(RichText::new(title).font(semibold(11.5)).color(t.text));
    });
    ui.add_space(2.0);
}

fn caption(ui: &mut Ui, t: &Tokens, text: &str) {
    inset(ui, |ui| {
        ui.label(RichText::new(text).font(regular(10.0)).color(t.text_tertiary));
    });
    ui.add_space(6.0);
}

/// A bordered card; with `clickable`, `true` when it was clicked. A card holding its own buttons
/// is not clickable: its hit area would sit above them.
fn card(ui: &mut Ui, t: &Tokens, name: &str, clickable: bool, add: impl FnOnce(&mut Ui)) -> bool {
    let clicked = inset(ui, |ui| {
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
    });
    ui.add_space(6.0);
    clicked
}

/// A command to type in a terminal, with a Copy button.
fn command_hint(ui: &mut Ui, t: &Tokens, text: &str, command: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(regular(10.0)).color(t.text_secondary));
    ui.horizontal(|ui| {
        egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(4)).inner_margin(Margin::symmetric(6, 3)).show(ui, |ui| {
            let shown = widgets::elide_font(ui, command, (ui.available_width() - 60.0).max(40.0), egui::FontId::monospace(10.0));
            ui.label(RichText::new(shown).font(egui::FontId::monospace(10.0)).color(t.text));
        });
        if ui.small_button(tr("Copy")).on_hover_text(command).clicked() {
            ui.ctx().copy_text(command.to_string());
        }
    });
}

fn primary_button(ui: &mut Ui, t: &Tokens, label: &str) -> bool {
    let resp =
        ui.add(egui::Button::new(RichText::new(label).font(semibold(10.5)).color(t.accent_on)).fill(t.accent).corner_radius(CornerRadius::same(6)));
    a11y::named_button(&resp, label);
    resp.clicked()
}

/// A small rounded button in the composer's footer; `on` draws it highlighted.
fn pill(ui: &mut Ui, t: &Tokens, label: &str, on: bool) -> egui::Response {
    let font = regular(10.5);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, if on { t.accent_text } else { t.text_secondary });
    let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 14.0, 22.0), Sense::click());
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
    ui.painter().circle_filled(rect.center(), 13.0, fill);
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

fn user_bubble(ui: &mut Ui, t: &Tokens, text: &str) {
    inset(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let max = ui.available_width() * 0.85;
            egui::Frame::NONE.fill(t.selected_row).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                ui.set_max_width(max);
                // The bubble sits on the right; its text reads from the left.
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).font(regular(12.0)).color(t.text)).wrap().selectable(true));
                });
            });
        });
    });
    ui.add_space(10.0);
}

/// The agent's answer, with the little Markdown models write (headings, lists, bold) made plain.
/// An answer, with light Markdown: headings, bullets, and fenced code in its own box with Copy.
/// Returns the code whose Copy was clicked.
fn assistant_text(ui: &mut Ui, t: &Tokens, text: &str) -> Option<String> {
    let mut copy = None;
    inset(ui, |ui| {
        let mut code: Option<(String, Vec<&str>)> = None;
        let mut blocks = 0;
        for line in text.trim().lines() {
            let trimmed = line.trim_start();
            if let Some(rest) = trimmed.strip_prefix("```") {
                match code.take() {
                    Some((lang, lines)) => {
                        if let Some(c) = code_block(ui, t, &lang, &lines.join("\n"), blocks) {
                            copy = Some(c);
                        }
                        blocks += 1;
                    }
                    None => code = Some((rest.trim().to_string(), Vec::new())),
                }
                continue;
            }
            if let Some((_, lines)) = &mut code {
                lines.push(line);
                continue;
            }
            if trimmed.is_empty() {
                ui.add_space(5.0);
                continue;
            }
            let (font, body, bullet) = if let Some(h) = trimmed.strip_prefix("### ").or(trimmed.strip_prefix("## ")).or(trimmed.strip_prefix("# ")) {
                (semibold(12.5), h, false)
            } else if let Some(b) = trimmed.strip_prefix("- ").or(trimmed.strip_prefix("* ")) {
                (regular(12.0), b, true)
            } else {
                (regular(12.0), trimmed, false)
            };
            let body = body.replace("**", "").replace('`', "");
            if bullet {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").font(font.clone()).color(t.text_secondary));
                    ui.add(egui::Label::new(RichText::new(body).font(font).color(t.text)).wrap().selectable(true));
                });
            } else {
                ui.add(egui::Label::new(RichText::new(body).font(font).color(t.text)).wrap().selectable(true));
            }
        }
        // A block still streaming (no closing fence yet).
        if let Some((lang, lines)) = code
            && let Some(c) = code_block(ui, t, &lang, &lines.join("\n"), blocks)
        {
            copy = Some(c);
        }
    });
    ui.add_space(10.0);
    copy
}

/// Fenced code: its language and Copy above, the code in monospace, scrolling both ways.
fn code_block(ui: &mut Ui, t: &Tokens, lang: &str, code: &str, n: usize) -> Option<String> {
    let mut copy = None;
    ui.add_space(4.0);
    egui::Frame::NONE.fill(t.field).stroke(Stroke::new(1.0, t.border)).corner_radius(CornerRadius::same(6)).inner_margin(Margin::same(8)).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let label = if lang.is_empty() { tr("Code").to_string() } else { lang.to_string() };
                ui.label(RichText::new(label).font(regular(9.5)).color(t.text_tertiary));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if quiet_button(ui, t, tr("Copy"), tr("Copy this code")) {
                        copy = Some(code.to_string());
                    }
                });
            });
            egui::ScrollArea::both().id_salt(("agent-code", n, code.len())).max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(code).font(egui::FontId::monospace(10.5)).color(t.text)).extend().selectable(true));
            });
        },
    );
    ui.add_space(4.0);
    copy
}

/// A run of tool calls as one line ("5 steps"), opened to show each.
fn tool_group(ui: &mut Ui, t: &Tokens, start: usize, tools: &[Entry]) -> Option<Vec<u64>> {
    let mut show = None;
    let running = tools.iter().any(|e| matches!(e, Entry::Tool { state: ToolState::Running, .. }));
    let failed = tools.iter().filter(|e| matches!(e, Entry::Tool { state: ToolState::Failed, .. })).count();
    let id = ui.scope_id().with(("agent-tools", start));
    let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    inset(ui, |ui| {
        let summary = if running {
            match tools.iter().rev().find_map(|e| match e {
                Entry::Tool { title, state: ToolState::Running, .. } => Some(title.as_str()),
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
        };
        let (color, mark) = if running {
            (t.text_secondary, "")
        } else if failed > 0 {
            (t.warning, "!")
        } else {
            (t.success, "✓")
        };
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), t.hover);
        }
        let mut x = rect.min.x + 6.0;
        if running {
            let sr = egui::Rect::from_center_size(pos2(x + 6.0, rect.center().y), vec2(12.0, 12.0));
            egui::Spinner::new().size(12.0).paint_at(ui, sr);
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
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        if open {
            for e in tools {
                let Entry::Tool { title, summary, state, layers } = e else { continue };
                let (c, m) = match state {
                    ToolState::Running => (t.text_secondary, "…"),
                    ToolState::Ok => (t.success, "✓"),
                    ToolState::Failed => (t.danger, "!"),
                };
                ui.horizontal_top(|ui| {
                    ui.add_space(8.0);
                    ui.label(RichText::new(m).font(semibold(10.0)).color(c));
                    ui.vertical(|ui| {
                        ui.label(RichText::new(title.as_str()).font(egui::FontId::monospace(10.0)).color(t.text));
                        if !summary.is_empty() {
                            let shown: String = summary.chars().take(160).collect();
                            ui.add(egui::Label::new(RichText::new(shown).font(regular(10.0)).color(t.text_tertiary)).wrap());
                        }
                        if !layers.is_empty()
                            && quiet_button(ui, t, &layer_count(layers.len()), tr("Select the layers this step changed and zoom to them"))
                        {
                            show = Some(layers.clone());
                        }
                    });
                });
            }
        }
    });
    ui.add_space(8.0);
    show
}

/// "Show 3 layers": the button that selects what an answer or a step changed.
fn layer_count(n: usize) -> String {
    if n == 1 { tr("Show 1 layer").to_string() } else { trf("Show {count} layers", &[("count", &n)]) }
}

/// The line after an answer that changed the canvas: what it changed, Show, and Undo or Redo.
fn changes_row(ui: &mut Ui, t: &Tokens, entry: &Entry, can_undo: bool, can_redo: bool, i: usize) -> Option<Action> {
    let Entry::Changes { layers, steps, undone, .. } = entry else { return None };
    let (steps, undone) = (*steps, *undone);
    let mut picked = None;
    inset(ui, |ui| {
        egui::Frame::NONE.fill(t.field).corner_radius(CornerRadius::same(6)).inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let what = if undone {
                    tr("Changes undone").to_string()
                } else if layers.is_empty() {
                    tr("Changed the file").to_string()
                } else if layers.len() == 1 {
                    tr("Changed 1 layer").to_string()
                } else {
                    trf("Changed {count} layers", &[("count", &layers.len())])
                };
                let resp = ui.label(RichText::new(&what).font(regular(10.5)).color(t.text_secondary));
                a11y::label(&resp, &what);
                if !undone && !layers.is_empty() && quiet_button(ui, t, tr("Show"), tr("Select the changed layers and zoom to them")) {
                    picked = Some(Action::ShowLayers(layers.to_vec()));
                }
                if undone {
                    if can_redo && quiet_button(ui, t, tr("Redo"), tr("Bring this answer's changes back")) {
                        picked = Some(Action::RedoChanges(i));
                    }
                } else if steps > 0 {
                    let hint = if can_undo {
                        tr("Undo every change this answer made")
                    } else {
                        tr("Only the last answer can be undone here, while nothing else changed since. Use Edit > Undo for single steps.")
                    };
                    let resp = ui.add_enabled(
                        can_undo,
                        egui::Button::new(RichText::new(tr("Undo")).font(regular(10.0)).color(t.text_tertiary)).small().frame(false),
                    );
                    a11y::named_button(&resp, tr("Undo"));
                    if resp.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
                        picked = Some(Action::UndoChanges(i));
                    }
                }
            });
        });
    });
    ui.add_space(8.0);
    picked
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

fn note(ui: &mut Ui, t: &Tokens, text: &str) {
    inset(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(text).font(regular(10.5)).color(t.text_tertiary));
        });
    });
    ui.add_space(8.0);
}

/// A failed turn; `true` when the person asked to check the connection.
/// A failed turn: `Some(true)` to try it again, `Some(false)` to check the connection.
fn error_card(ui: &mut Ui, t: &Tokens, text: &str, can_retry: bool) -> Option<bool> {
    let mut picked = None;
    inset(ui, |ui| {
        egui::Frame::NONE
            .fill(t.danger.gamma_multiply(0.08))
            .stroke(Stroke::new(1.0, t.danger.gamma_multiply(0.5)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(tr("Something went wrong")).font(semibold(11.0)).color(t.danger));
                ui.add(egui::Label::new(RichText::new(text).font(regular(10.5)).color(t.text)).wrap().selectable(true));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if can_retry && ui.small_button(tr("Try again")).clicked() {
                        picked = Some(true);
                    }
                    if ui.small_button(tr("Check the connection")).clicked() {
                        picked = Some(false);
                    }
                });
            });
    });
    ui.add_space(8.0);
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

/// A small text button in the secondary colour (Copy, Edit).
fn quiet_button(ui: &mut Ui, t: &Tokens, label: &str, hint: &str) -> bool {
    let resp = ui.add(egui::Button::new(RichText::new(label).font(regular(10.0)).color(t.text_tertiary)).small().frame(false));
    a11y::named_button(&resp, label);
    resp.on_hover_text(hint).clicked()
}

/// A tiny × button; `true` when clicked.
fn small_x(ui: &mut Ui, t: &Tokens, name: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
    if resp.hovered() {
        ui.painter().circle_filled(rect.center(), 7.0, t.hover);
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
    let font = regular(10.5);
    let shown = widgets::elide_font(ui, name, 120.0, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, t.text);
    let w = 6.0 + 12.0 + 4.0 + galley.size().x + if removable { 20.0 } else { 8.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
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

/// An attached image: a thumbnail and its name; `true` when its × was clicked.
fn image_chip(ui: &mut Ui, t: &Tokens, img: &Attachment) -> bool {
    let font = regular(10.5);
    let shown = widgets::elide_font(ui, &img.name, 100.0, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, t.text);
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
    a11y::image(&resp, &trf("Attached image {name}", &[("name", &img.name)]));
    let xr = egui::Rect::from_center_size(pos2(rect.max.x - 10.0, rect.center().y), vec2(14.0, 14.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(xr));
    small_x(&mut child, t, &trf("Remove image {name}", &[("name", &img.name)]))
}

/// An image a past request carried: its name, not clickable.
fn image_name_chip(ui: &mut Ui, t: &Tokens, name: &str) {
    let font = regular(10.5);
    let shown = widgets::elide_font(ui, name, 120.0, font.clone());
    let galley = ui.painter().layout_no_wrap(shown, font, t.text_secondary);
    let (rect, resp) = ui.allocate_exact_size(vec2(26.0 + galley.size().x, 22.0), Sense::hover());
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
fn refs_row(ui: &mut Ui, t: &Tokens, layers: &[LayerRef], images: &[String], skills: &[String]) -> Option<u64> {
    let mut clicked = None;
    inset(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Min).with_main_wrap(true), |ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            for s in skills.iter().rev() {
                let _ = layer_chip(ui, t, &format!("/{s}"), icons::Icon::Library, false);
            }
            for img in images.iter().rev() {
                image_name_chip(ui, t, img);
            }
            for l in layers.iter().rev() {
                if let ChipClick::Body = layer_chip(ui, t, &l.name, icons::Icon::Frame, false) {
                    clicked = Some(l.id);
                }
            }
        });
    });
    ui.add_space(4.0);
    clicked
}

fn approval_ui(ui: &mut Ui, t: &Tokens, index: usize, approval: &Approval, action: &mut Option<Action>) {
    inset(ui, |ui| {
        egui::Frame::NONE.fill(t.panel).stroke(Stroke::new(1.0, t.warning)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::same(10)).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                let title = trf("The agent wants to: {reason}", &[("reason", &tr(&approval.reason))]);
                let resp = ui.add(egui::Label::new(RichText::new(&title).font(semibold(11.0)).color(t.text)).wrap());
                a11y::status(&resp, &title, &approval.name);
                let detail = approval_detail(&approval.args);
                let detail = if detail.is_empty() { approval.name.clone() } else { detail };
                ui.label(RichText::new(detail).font(egui::FontId::monospace(10.0)).color(t.text_secondary));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, t, tr("Allow")) {
                        *action = Some(Action::Allow(index));
                    }
                    if ui.button(RichText::new(tr("Deny")).font(regular(10.5))).clicked() {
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

/// The most of a conversation's words handed to a new command-line agent conversation.
const SO_FAR_CHARS: usize = 8_000;

/// What was said in a conversation, for the new command-line agent conversation of a file saved
/// under another name when the program can't branch the original's: the latest exchanges.
fn conversation_so_far(entries: &[Entry]) -> Option<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut left = SO_FAR_CHARS;
    for e in entries.iter().rev() {
        let line = match e {
            Entry::User(t) => format!("Person: {}", t.trim()),
            Entry::Assistant(t) if !t.trim().is_empty() => format!("Agent: {}", t.trim()),
            _ => continue,
        };
        let Some(rest) = left.checked_sub(line.len()) else {
            // The latest words go in clipped rather than none at all.
            if lines.is_empty() {
                lines.push(line.chars().take(SO_FAR_CHARS).collect());
            }
            break;
        };
        left = rest;
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    Some(format!("This conversation goes on from an earlier one about this design. What was said there:\n\n{}", lines.join("\n\n")))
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

/// Each frame: an open document that was saved under a new name keeps its
/// conversation under that name at once, whichever conversation shows (or none), so the next
/// session finds it there.
pub fn track_files(app: &mut FigApp) {
    // Every open file, the Agent tab opened or not: one reopened with a chat and saved under a new
    // name before the chat shows still takes it along.
    let keys: Vec<(u64, String)> = app.session.docs.iter().map(|d| (d.uid, key_of(&app.session, d))).collect();
    if keys.iter().any(|(uid, key)| app.chat.doc_keys.get(uid).is_some_and(|was| was != key)) {
        // Where the chats are kept.
        let path = app.services.agent_config_path();
        app.chat.ensure_loaded(path);
    }
    let open: std::collections::HashSet<u64> = keys.iter().map(|(uid, _)| *uid).collect();
    for (uid, key) in keys {
        app.chat.track(uid, &key);
    }
    app.chat.forget_closed(&open);
}

impl Chat {
    /// Let go of what was kept for open documents that closed since (their composers with any
    /// images, their waiting requests, the names they were known by): a file opened again is
    /// another open document. Its conversation's own files, and the turn running now, stay.
    fn forget_closed(&mut self, open: &std::collections::HashSet<u64>) {
        self.composers.retain(|uid, _| open.contains(uid));
        self.waiting.retain(|uid, _| open.contains(uid));
        self.doc_keys.retain(|uid, _| open.contains(uid));
        self.parked.retain(|_, (_, _, uid)| uid.is_none_or(|uid| open.contains(&uid)));
        self.last_sent.retain(|_, r| r.doc.is_none_or(|uid| open.contains(&uid)));
    }

    /// The open documents something is kept for.
    #[cfg(test)]
    pub(crate) fn kept_for(&self) -> std::collections::BTreeSet<u64> {
        let parked = self.parked.values().filter_map(|(_, _, uid)| *uid);
        let sent = self.last_sent.values().filter_map(|r| r.doc);
        self.composers.keys().chain(self.waiting.keys()).chain(self.doc_keys.keys()).copied().chain(parked).chain(sent).collect()
    }
}

/// The open document a save prepared in `s` writes (its uid) and its chat's key as it was then.
pub(crate) fn saved_file(s: &figcraft_engine::Session) -> Option<(u64, String)> {
    let ds = s.docs.get(figcraft_engine::branches::file_tab(s))?;
    Some((ds.uid, key_of(s, ds)))
}

/// A save of `source` ([`saved_file`]) finished with `result`. When its tab closed while it was
/// written, nothing open is left to notice the new name: its chat goes to the new file here, so
/// the file opened again finds it.
pub(crate) fn saved_after_close(app: &mut FigApp, source: Option<(u64, String)>, result: &Value) {
    let (Some((uid, was)), Some(path)) = (source, result.get("path").and_then(Value::as_str)) else { return };
    let now = slug(path);
    if was == now || app.session.docs.iter().any(|d| d.uid == uid) {
        return;
    }
    let config = app.services.agent_config_path();
    app.chat.ensure_loaded(config);
    app.chat.renamed(uid, &was, &now);
    app.chat.doc_keys.remove(&uid);
}

/// The document the panel's conversation belongs to.
fn document_key(app: &FigApp) -> Option<String> {
    Some(key_of(&app.session, app.session.ds().ok()?))
}

/// The conversation key of open document `ds`: what the next session reopens it by (its path, a
/// branch of a saved file, or an online file's server and id), so its chat comes back with it. One
/// never saved is keyed by its name and the open document itself, for this run: two new files
/// share a name, never a conversation.
fn key_of(session: &figcraft_engine::Session, ds: &figcraft_engine::DocState) -> String {
    let raw = match session.saved_tab(ds) {
        Some(figcraft_engine::restore::SavedTab { path: Some(path), branch: None, .. }) => path,
        Some(figcraft_engine::restore::SavedTab { path: Some(path), branch: Some(branch), .. }) => format!("branch:{branch}:{path}"),
        Some(figcraft_engine::restore::SavedTab { server: Some(server), file: Some(file), .. }) => format!("online:{server}:{file}"),
        _ => format!("untitled:{}:{}:{}", ds.doc.name, run_stamp(), ds.uid),
    };
    slug(&raw)
}

/// When this run of the app started: open documents' uids start over in each run.
fn run_stamp() -> u128 {
    static STAMP: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    *STAMP.get_or_init(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
}

/// The conversation's file and open document on screen, for [`Chat::sync_document`].
fn on_screen(app: &FigApp) -> (Option<String>, Option<u64>) {
    match chat_file(app) {
        Some(uid) => (document_key(app), Some(uid)),
        None => (None, None),
    }
}

/// The open document in front that the chat may show and act on (its uid): in a window of its own,
/// only one of the window it was moved out of, never one another window has in front (that window's
/// last tab closed).
fn chat_file(app: &FigApp) -> Option<u64> {
    let front = app.session.ds().ok()?.uid;
    (app.chat.popped.is_none() || app.windows.of(front) == owner(app)).then_some(front)
}

/// Where earlier versions kept the chat of open document `ds` when it is a branch or an online
/// file: under its name, as a file never saved is kept, so any file of that name may have written
/// there ([`Chat::list_conversations`] offers it, nothing attaches it).
fn legacy_key(session: &figcraft_engine::Session, ds: &figcraft_engine::DocState) -> Option<String> {
    match session.saved_tab(ds)? {
        figcraft_engine::restore::SavedTab { branch: Some(_), .. } | figcraft_engine::restore::SavedTab { server: Some(_), file: Some(_), .. } => {
            Some(slug(&format!("untitled:{}", ds.doc.name)))
        }
        _ => None,
    }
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

/// The Agent tab, filling the left panel: the conversation, or while it is in a window of its own,
/// a way to that window and back.
pub fn panel(app: &mut FigApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if app.chat.popped.is_some() && crate::present::pops_out(&ctx) {
        elsewhere(app, ui, &ctx);
        return;
    }
    conversation(app, ui, &ctx);
}

/// The conversation with its header, composer and screens, in the side panel or in its own window.
fn conversation(app: &mut FigApp, ui: &mut Ui, ctx: &egui::Context) {
    let ctx = ctx.clone();
    app.chat.pop = crate::present::pops_out(&ctx).then_some(app.chat.popped.is_some());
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

/// The agent's events into the conversation, and a turn they ended finished and saved.
fn take_events(app: &mut FigApp) {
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
    app.chat.finish_turn(&app.session);
    if was_running && !app.chat.running {
        app.chat.save_entries();
    }
}

/// How long the conversation goes undrawn before the app's background pass takes the agent's
/// events in its place.
const UNDRAWN_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

/// The app's background pass (call once per pass of the main window): while no panel or window
/// draws the conversation (the Agent tab closed, its window on another tab), its turn still goes
/// on: the agent's events go into it and a finished turn's answer is saved, as a drawn one would,
/// so the file keeps it even if the app closes before the chat shows again.
pub fn background(app: &mut FigApp, ctx: &egui::Context) {
    if app.chat.worker.is_none() {
        return;
    }
    if app.chat.drawn.is_some_and(|t| t.elapsed() < UNDRAWN_AFTER) {
        // Drawn just now: its frames take the events. Looked at again if it stops drawing.
        if app.chat.running {
            crate::repaint_in(ctx, UNDRAWN_AFTER.as_secs_f64());
        }
        return;
    }
    take_events_unseen(app);
}

/// How long quitting waits for the agent to finish what it was given: a turn whose answer is on
/// its way, its context kept, a conversation moved to a saved copy. A turn still waiting on its
/// model past that is not waited for.
pub(crate) const SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The app is closing (the main window's close, or the desktop shutdown, which an exit can reach
/// without it): the agent finishes what it was given, for [`SETTLE_LIMIT`] at most, then what it
/// sent that no frame took in yet goes into the conversation, and a turn it ended is saved,
/// however recently the chat was drawn.
/// Both of those can run for one quit: they share one deadline, so it waits [`SETTLE_LIMIT`] in all.
pub fn settle(app: &mut FigApp) {
    let by = *app.chat.settle_by.get_or_insert_with(|| std::time::Instant::now() + SETTLE_LIMIT);
    let Some(worker) = app.chat.worker.as_ref() else { return };
    worker.flush(by.saturating_duration_since(std::time::Instant::now()));
    take_events_unseen(app);
}

/// [`take_events`] in the window the turn works in, as its frames would.
fn take_events_unseen(app: &mut FigApp) {
    let window = app.chat.window.filter(|w| app.windows.exists(*w)).unwrap_or(0);
    if crate::windows::as_window(app, window, take_events).is_none() {
        take_events(app);
    }
}

/// Each frame before the panel draws: the agent's events, the queue, the selection, what an @ or
/// a / matches, dropped and pasted images, and a worker that ended.
fn prepare(app: &mut FigApp, ui: &mut Ui, ctx: &egui::Context) {
    let path = app.services.agent_config_path();
    app.chat.ensure_loaded(path);
    app.chat.drawn = Some(std::time::Instant::now());
    take_events(app);
    // New chat asked for during the turn opens now that the turn's last events are in.
    if app.chat.pending_new_chat && !app.chat.running {
        app.chat.pending_new_chat = false;
        app.chat.new_conversation();
        app.chat.error = None;
        app.chat.focus_composer = true;
    }
    // A request queued behind the turn that just ended goes first, in the file it was typed for,
    // even where another tab came to the front meanwhile (Ask agent there waits its turn).
    send_queued_in_its_file(app, ctx);
    // With the turn over, the conversation of the file now in front shows before its composer
    // draws or takes a key.
    let (key, uid) = on_screen(app);
    app.chat.sync_document(key, uid);
    app.chat.legacy_key = if shows_this_file(app) { app.session.ds().ok().and_then(|ds| legacy_key(&app.session, ds)) } else { None };
    arrive(app, ctx);
    // The next queued request goes once the turn is over (not after a failure: the person may want
    // to fix the connection first), and only into the file and conversation it was typed in.
    if !app.chat.running && !app.chat.turn_failed && !app.chat.queue.is_empty() && document_key(app) == app.chat.doc_key {
        let request = app.chat.queue.remove(0);
        send_queued(app, ctx, request);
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
        (Some((_, q)), Ok(doc)) if shows_this_file(app) => mention_candidates(doc, q),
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
        // Waiting to move on to another window's file, it takes no request.
        Some(Action::Send | Action::SendText(_)) if app.chat.handing_over() => {}
        // What acts on the canvas acts only on the file whose conversation shows, in the chat's own
        // window: never on one another tab or window has in front.
        Some(
            Action::SelectLayer(_)
            | Action::ShowLayers(_)
            | Action::UndoChanges(_)
            | Action::RedoChanges(_)
            | Action::RenameLayers
            | Action::AttachRender,
        ) if !shows_this_file(app) => {}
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
        Some(Action::Retry) => {
            // The request this conversation's failed turn sent, as it went, beside whatever the
            // composer holds: that stays for the person.
            if let Some(request) = app.chat.replayable().cloned() {
                let kept = app.chat.take_composer();
                app.chat.draft = request.text.clone();
                app.chat.retry = Some(request);
                send(app, ctx);
                let _ = app.chat.take_composer();
                app.chat.put_composer(kept);
            }
        }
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
            if let Some(a) = app.chat.approvals.get(i) {
                let _ = a.reply.send(true);
            }
            app.chat.approvals.clear();
        }
        Some(Action::Deny(i)) => {
            if let Some(a) = app.chat.approvals.get(i) {
                let _ = a.reply.send(false);
            }
            app.chat.approvals.clear();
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
        Some(Action::PopOut) => {
            set_window(app, ctx, None);
        }
        Some(Action::Use(_) | Action::Remove(_) | Action::RemoveImage(_) | Action::Unqueue(_)) | None => {}
    }
}

/// The next request queued in the conversation on screen, sent in its file while another tab is in
/// front, of the same window or (in the side panel) of another one: that tab's conversation shows
/// only once this one's queue is done. (Its file in front, [`prepare`] sends it as usual.)
fn send_queued_in_its_file(app: &mut FigApp, ctx: &egui::Context) {
    if app.chat.running || app.chat.turn_failed || app.chat.queue.is_empty() {
        return;
    }
    let Some(doc) = app.chat.live_doc else { return };
    let Some(i) = app.session.docs.iter().position(|d| d.uid == doc) else { return };
    let home = app.windows.of(doc);
    // In the side panel the conversation follows the window in front, so it goes through the window
    // the turn before it was pinned to; in a window of its own, only the one it was moved out of.
    let theirs = home == owner(app) || (app.chat.popped.is_none() && app.chat.window == Some(home));
    if i == app.session.active || !theirs || key_of_uid(app, doc) != app.chat.doc_key {
        return;
    }
    let front = std::mem::replace(&mut app.session.active, i);
    let focused = std::mem::replace(&mut app.windows.focused, home);
    let request = app.chat.queue.remove(0);
    send_queued(app, ctx, request);
    app.windows.focused = focused;
    if front < app.session.docs.len() {
        app.session.active = front;
    }
}

/// The conversation key of open document `uid`.
fn key_of_uid(app: &FigApp, uid: u64) -> Option<String> {
    app.session.docs.iter().find(|d| d.uid == uid).map(|d| key_of(&app.session, d))
}

/// Send a queued `request` as it was queued, with its own images, layers, skills and
/// instructions: what the composer holds meanwhile, and the selection now, stay for the person's
/// own next request.
fn send_queued(app: &mut FigApp, ctx: &egui::Context, request: Composer) {
    let kept = app.chat.take_composer();
    let selection = std::mem::take(&mut app.chat.selection);
    app.chat.put_composer(request);
    send(app, ctx);
    let unsent = app.chat.take_composer();
    app.chat.selection = selection;
    app.chat.put_composer(kept);
    if !unsent.draft.is_empty() {
        // Not sent (no connection): it waits at the head of the queue, held like after a failed turn.
        app.chat.queue.insert(0, unsent);
        app.chat.turn_failed = true;
    }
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
    let text = app.chat.draft.trim().to_string();
    if text.is_empty() {
        return;
    }
    if app.chat.running {
        // Typed while the agent works: it goes when the turn is over, with what went with it.
        let mut request = app.chat.take_composer();
        request.draft = text;
        app.chat.queue.push(app.chat.with_selection(request));
        app.chat.retry = None;
        return;
    }
    // A turn works in the file in front in the chat's own window, never one another window has
    // in front: with none there (its last tab closed, Home showing), the request stays in the
    // composer.
    if work_file(app).is_none() {
        app.chat.error = Some(tr("Open a file in this window to ask the agent about it.").to_string());
        app.chat.retry = None;
        return;
    }
    if app.chat.worker.is_none() && !app.chat.start_worker(ctx) {
        app.chat.retry = None;
        return;
    }
    let retry = app.chat.retry.take();
    // Try again repeats the request as it went: its instructions, skills, images, layers and
    // number of versions, not what the composer holds, the canvas selects or Versions says now.
    let variants = retry.as_ref().map_or_else(|| if in_place { 1 } else { app.chat.agents.variants.clamp(1, 3) }, |r| r.variants);
    let (hidden, skill_names, image_names, images, layers) = match retry {
        Some(r) => (r.hidden, r.skills, r.image_names, r.images, r.layers),
        None => {
            let mut layers: Vec<LayerRef> =
                app.chat.selection.iter().map(|(l, _)| l.clone()).filter(|l| !app.chat.excluded.contains(&l.id)).collect();
            for (l, _) in std::mem::take(&mut app.chat.mentioned) {
                if !layers.iter().any(|x| x.id == l.id) {
                    layers.push(l);
                }
            }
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
            (hidden, skill_names, image_names, images, layers)
        }
    };
    let request = SentRequest {
        text: text.clone(),
        hidden: hidden.clone(),
        skills: skill_names.clone(),
        image_names: image_names.clone(),
        images: images.clone(),
        layers: layers.clone(),
        variants,
        doc: work_file(app),
    };
    app.chat.last_sent.insert(app.chat.conv().unwrap_or_default(), request);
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
    app.chat.entries.push(Entry::User(text));
    app.chat.entries.push(Entry::Assistant(String::new()));
    app.chat.running = true;
    // In a window of its own, the conversation works in the window it was moved out of.
    app.chat.window = Some(owner(app));
    app.chat.begin_turn(&app.session);
    let sent = app.chat.worker.as_ref().map(|w| w.send_turn_with(model_text, context, images));
    if let Some(Err(e)) = sent {
        app.chat.entries.push(Entry::Error(e));
        app.chat.running = false;
        app.chat.turn_failed = true;
    }
}

/// The open document a turn sent now works in (its uid): the one in front in the window the
/// conversation belongs to (the one it was moved out of, when in its own window), when that
/// window shows a file of its own.
fn work_file(app: &FigApp) -> Option<u64> {
    let front = app.session.ds().ok()?.uid;
    (!app.ui.home && app.windows.of(front) == owner(app)).then_some(front)
}

/// The window the conversation works in: the one it was moved out of while in a window of its
/// own, else the one in front.
fn owner(app: &FigApp) -> u64 {
    app.chat.popped.as_ref().map_or(app.windows.focused, |p| p.home)
}

/// Everything a request carries besides the person's words: the skills, the design system and
/// documents, the pages and the layers' design context. The documents get what is left of the
/// smallest request a model takes after the rest, the person's `words` and the `images`.
pub(crate) fn request_context(app: &mut FigApp, layers: &[LayerRef], words: &str, images: &[figcraft_agent::neutral::Image]) -> Option<String> {
    let selection = selection_context(app, layers);
    let pages = pages_context(app);
    let skills = skills_catalog(&mut app.chat);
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
    // The chips are the layers of the file whose conversation shows: while a turn keeps another
    // file's on screen (a tab switched to meanwhile), that file's selection isn't offered, as an @
    // isn't, so nothing queued there names its layers.
    if !shows_this_file(app) {
        if !app.chat.selection.is_empty() {
            app.chat.selection.clear();
            app.chat.excluded.clear();
            app.chat.sel_kind = Default::default();
        }
        return;
    }
    let ids = app.session.selection();
    let raw: Vec<u64> = ids.iter().map(|i| i.0).collect();
    let doc = app.session.ds().ok().map(|d| d.uid);
    if app.chat.selection_doc == doc && app.chat.selection.iter().map(|(l, _)| l.id).eq(raw.iter().copied()) {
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
    app.chat.selection = selected_layers(app);
    app.chat.selection_doc = doc;
}

/// The layers selected in the file in front, with their icons.
fn selected_layers(app: &FigApp) -> Vec<(LayerRef, icons::Icon)> {
    let Ok(doc) = app.session.doc() else { return Vec::new() };
    app.session
        .selection()
        .iter()
        .filter_map(|id| doc.node(*id).map(|n| (LayerRef { id: id.0, name: n.name.clone() }, crate::panels::layers::node_icon(doc, *id))))
        .collect()
}

/// Whether the file in front is the one whose conversation shows (or none shows yet).
/// Never one the chat may not act on ([`chat_file`]); in a window of its own, never one Home hides
/// in the window it was moved out of, as for Send ([`work_file`]).
fn shows_this_file(app: &FigApp) -> bool {
    let front = if app.chat.popped.is_some() { work_file(app) } else { chat_file(app) };
    let Some(front) = front else { return false };
    app.chat.live_doc.is_none() || Some(front) == app.chat.live_doc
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
            let lead = ui.add_sized(vec2(side, 20.0), egui::Label::new(RichText::new(*start).font(font.clone()).color(t.text_secondary)));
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
            let trail = ui.add_sized(vec2(side, 20.0), egui::Label::new(RichText::new(*end).font(font.clone()).color(t.text_secondary)));
            a11y::label(&trail, end);
        });
    }
    let label = tone_label(*tone);
    let mut picked = None;
    if ready {
        let resp = ui.label(RichText::new(&label).font(regular(10.0)).color(t.text_secondary));
        a11y::announce(&resp, &label);
        let ask = tr("Rewrite in this tone");
        if ask_row(ui, t, ask) {
            picked = Some(Action::SendInPlace(tone_prompt(*tone)));
        }
    } else {
        let why = trf("{tone}. Connect a model to rewrite the text in this tone.", &[("tone", &label)]);
        let resp = ui.label(RichText::new(&why).font(regular(10.0)).color(t.text_secondary));
        a11y::announce(&resp, &why);
        let connect = tr("Connect a model…");
        if ask_row(ui, t, connect) {
            picked = Some(Action::OpenSettings);
        }
    }
    picked
}

/// Undo (or redo) the canvas changes of the answer at entry `i`, all its steps at once.
fn undo_changes(app: &mut FigApp, i: usize, undo: bool) {
    app.chat.finish_turn(&app.session);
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
        match f.bytes() {
            Ok(b) => app.chat.attach_png(ctx, name, &b),
            Err(e) => app.chat.error = Some(trf("Can't read {name}: {error}", &[("name", &name), ("error", &e)])),
        }
    }
}

/// The chat's own OS window.
fn chat_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("agent_chat_window")
}

/// The size the chat's own window first opens at.
pub(crate) const WINDOW_SIZE: egui::Vec2 = vec2(420.0, 720.0);

/// The chat's OS window at `place` (its size, and its position once it has one: a new one goes
/// where the system puts it), movable, resizable and with the window buttons (minimize, maximize).
/// With `own_title_bar` the system draws no frame and the window draws its title bar itself, as
/// the preview's window does there. The same `place` every frame: egui never moves or resizes the
/// window back.
pub(crate) fn window_builder(place: &Geometry, own_title_bar: bool) -> egui::ViewportBuilder {
    let extra = if own_title_bar { crate::present::PANE_TITLE_H } else { 0.0 };
    let builder = egui::ViewportBuilder::default()
        .with_title(tr("Agent"))
        .with_inner_size(place.size)
        .with_min_inner_size(vec2(300.0, 360.0 + extra))
        .with_resizable(true)
        .with_minimize_button(true)
        .with_maximize_button(true)
        .with_maximized(place.maximized)
        .with_decorations(!own_title_bar)
        .with_drag_and_drop(true);
    match place.pos {
        Some(p) => builder.with_position(p),
        None => builder,
    }
}

/// Move the conversation into an OS window of its own (`on`; `None` switches), or back into the
/// side panel of the window drawing now. Already in its window, it comes to the front and keeps
/// the window and file it works in (only *Ask agent…* moves it to another window's file, [`ask`]).
/// A build with one window (the browser) keeps it in the panel: `false` then.
pub(crate) fn set_window(app: &mut FigApp, ctx: &egui::Context, on: Option<bool>) -> bool {
    let on = on.unwrap_or(app.chat.popped.is_none());
    app.chat.focus_composer = true;
    if !on {
        let Some(p) = app.chat.popped.as_mut() else { return true };
        let home = if app.windows.exists(p.home) { p.home } else { 0 };
        if home != app.windows.current {
            // The conversation is that window's file's: it docks there, as that window draws.
            p.returning = true;
            ctx.request_repaint_of(crate::windows::viewport(home));
            return true;
        }
        app.chat.popped = None;
        dock(app, ctx);
        return true;
    }
    if !crate::present::pops_out(ctx) {
        return false;
    }
    let home = app.windows.current;
    match &mut app.chat.popped {
        Some(p) => {
            p.returning = false;
            ctx.send_viewport_cmd_to(chat_viewport(), egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(chat_viewport(), egui::ViewportCommand::Focus);
        }
        None => {
            app.chat.popped = Some(Popped::new(home, Geometry { size: WINDOW_SIZE, ..Geometry::default() }));
            wake_main(app, ctx);
            // The panel it leaves shows the file's layers again.
            if app.ui.left_tab == crate::LeftTab::Agent {
                app.ui.left_tab = crate::LeftTab::File;
            }
            app.chat.remember_tab(false);
        }
    }
    true
}

/// The conversation back in the side panel of the window drawing now, which it works in.
fn dock(app: &mut FigApp, ctx: &egui::Context) {
    wake_main(app, ctx);
    app.ui.versions = Default::default();
    app.ui.left_tab = crate::LeftTab::Agent;
    app.ui.open_left_panel();
    app.chat.remember_tab(true);
}

/// The session is kept in the main window's frame: a change to the chat's window made in another
/// window's frame (opened, closed, moved, resized) wakes it, so the session saved is never an old
/// one, even while the main window is idle.
fn wake_main(app: &FigApp, ctx: &egui::Context) {
    if app.windows.current != 0 {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

/// `agent.window {on?}`: the conversation in a window of its own, or back in the side panel. A
/// build with one window keeps it in the panel and says so.
pub(crate) fn window_request(app: &mut FigApp, on: Option<bool>) {
    if let Some(ctx) = app.ui_context.clone()
        && !set_window(app, &ctx, on)
    {
        app.toast(tr("The chat can't open in a new window here: this build has one window."));
    }
}

/// Put the conversation back in its own window at `geo`, moved out of window `home` (session
/// restore). Not where the build has one window.
pub(crate) fn restore_window(app: &mut FigApp, ctx: &egui::Context, home: u64, geo: Geometry) {
    if crate::present::pops_out(ctx) {
        app.chat.popped = Some(Popped::new(home, geo));
    }
}

/// The Agent tab while the conversation is in its own window: where it is, and a way back.
fn elsewhere(app: &mut FigApp, ui: &mut Ui, ctx: &egui::Context) {
    let t = Tokens::get(ctx);
    ui.add_space(20.0);
    heading(ui, &t, tr("The chat is in its own window"), tr("Close that window, or return the chat here, to have it in this panel again."));
    let (mut show, mut back) = (false, false);
    inset(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            show = primary_button(ui, &t, tr("Show chat window"));
            let resp = ui.add(egui::Button::new(RichText::new(tr("Return chat to the side panel")).font(regular(10.5)).color(t.text)));
            a11y::named_button(&resp, tr("Return chat to the side panel"));
            back = resp.clicked();
        });
    });
    if show {
        set_window(app, ctx, Some(true));
    }
    if back {
        set_window(app, ctx, Some(false));
    }
}

/// The chat's window moved on to the window it was asked for in, after a turn: it comes to the
/// front with its composer ready if it shows the document it was asked for, and leaves the
/// keyboard alone if another tab came to the front meanwhile (its composer then holds that tab's
/// draft, which nothing typed for the asked-for file may reach).
fn arrive(app: &mut FigApp, ctx: &egui::Context) {
    if app.chat.running {
        return;
    }
    let Some(doc) = app.chat.popped.as_mut().and_then(|p| p.arriving.take()) else { return };
    if doc.is_none() || doc == app.chat.live_doc {
        ctx.send_viewport_cmd_to(chat_viewport(), egui::ViewportCommand::Focus);
        app.chat.focus_composer = true;
    }
}

/// Draw the conversation in its own window while it is there: in the frame of the window it was
/// moved out of (call once per frame), whose file it shows and works in, as the side panel would.
/// That window gone, it works in the main window. Closing it puts the conversation back in the
/// side panel.
pub fn show_window(app: &mut FigApp, ctx: &egui::Context) {
    if app.chat.popped.is_none() {
        return;
    }
    if !crate::present::pops_out(ctx) {
        app.chat.popped = None;
        return;
    }
    // The turn it waited for is over, and the requests queued behind it there have gone (or wait
    // for the person after a failure): it moves on to the window it was asked for in.
    let busy = app.chat.running || !app.chat.queue.is_empty() && !app.chat.turn_failed;
    let next = app.chat.popped.as_mut().and_then(|p| if busy { None } else { p.next_home.take() }).filter(|(n, _)| app.windows.exists(*n));
    if let Some((next, doc)) = next {
        if let Some(p) = app.chat.popped.as_mut() {
            p.home = next;
            // It comes to the front with its composer ready once it shows the file it was asked
            // for ([`arrive`]).
            p.arriving = Some(doc);
        }
        ctx.request_repaint_of(crate::windows::viewport(next));
        // The saved session names the window it belongs to now.
        wake_main(app, ctx);
    }
    let Some(p) = app.chat.popped.as_mut() else { return };
    let home = if app.windows.exists(p.home) { p.home } else { 0 };
    p.home = home;
    if home != app.windows.current {
        // The agent's thread wakes the main window: while a turn runs, the window the chat draws
        // in follows, so what it streams shows.
        if app.windows.current == 0 && app.chat.running {
            ctx.request_repaint_of(crate::windows::viewport(home));
        }
        return;
    }
    if p.returning {
        app.chat.popped = None;
        dock(app, ctx);
        return;
    }
    let captions = crate::present::own_title_bar(app.ui.title_bar).then(|| crate::present::pane_captions(&app.ui.captions));
    let builder = window_builder(&p.place, captions.is_some());
    let mut back = false;
    ctx.show_viewport_immediate(chat_viewport(), builder, |ui, _| {
        let own = ui.ctx().clone();
        let t = Tokens::get(&own);
        let mut rect = ui.max_rect();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, t.panel);
        if let Some(captions) = &captions {
            crate::tabs::resize_edges(&own);
            let bar = egui::Rect::from_min_size(rect.min, vec2(rect.width(), crate::present::PANE_TITLE_H));
            back |= crate::present::pane_title_bar(ui, captions, bar, tr("Agent"));
            rect.min.y = bar.max.y;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| conversation(app, ui, &own));
        let mut moved = false;
        if let Some(p) = app.chat.popped.as_mut() {
            let was = p.geo;
            p.geo.track(&own);
            p.geo.settle(&own);
            moved = p.geo != was;
        }
        if moved {
            wake_main(app, &own);
        }
        back |= own.input(|i| i.viewport().close_requested());
    });
    if back {
        set_window(app, ctx, Some(false));
    } else if !app.chat.running && app.chat.popped.as_ref().is_some_and(|p| p.next_home.is_some()) {
        // The turn it waited for just ended: the next frame moves it on.
        ctx.request_repaint();
    }
}

/// Open the Agent tab with the selection attached and the composer ready; with `prompt`, send it
/// (or queue it behind a running request). The canvas's context menu and ⌘⇧M come here.
pub fn ask(app: &mut FigApp, prompt: Option<&str>) {
    let ctx = app.ui_context.clone();
    let path = app.services.agent_config_path();
    app.chat.ensure_loaded(path);
    // A request queued behind a turn that ended while no frame drew the chat goes first, in its own
    // file, as the chat's next frame would send it: this file's request then waits its turn.
    if let Some(ctx) = &ctx {
        send_queued_in_its_file(app, ctx);
    }
    let popped = app.chat.popped.is_some() && ctx.as_ref().is_some_and(crate::present::pops_out);
    // The file in front where it was asked: its conversation is the one asked for.
    let (key, uid) = (document_key(app), app.session.ds().ok().map(|d| d.uid));
    let elsewhere = app.chat.running && key != app.chat.doc_key;
    if let (true, Some(ctx)) = (popped, &ctx) {
        // In its own window, which comes to the front and works in this window's file from now on;
        // while another file's turn runs (in another window, or another tab of this one), once that
        // turn is over. Until then it stays where it is, without the keyboard, and its composer
        // takes nothing: what is typed for this file can't go to the other one.
        let (here, running) = (app.windows.current, app.chat.running);
        let mut deferred = false;
        if let Some(p) = app.chat.popped.as_mut() {
            deferred = running && (p.home != here || elsewhere);
            p.next_home = deferred.then_some((here, uid));
            p.arriving = None;
            if !running && p.home != here {
                p.home = here;
                // The saved session names the window it belongs to now.
                wake_main(app, ctx);
            }
        }
        if !deferred {
            set_window(app, ctx, Some(true));
        }
    } else {
        app.ui.versions = Default::default();
        app.ui.left_tab = crate::LeftTab::Agent;
        app.ui.open_left_panel();
        app.chat.remember_tab(true);
    }
    // The request is this file's: its conversation is on screen before its selection and the
    // prompt go in (a running turn keeps the conversation it started with).
    app.chat.sync_document(key.clone(), uid);
    if !elsewhere {
        app.chat.settings_open = false;
        app.chat.excluded.clear();
        refresh_selection(app);
    }
    let Some(prompt) = prompt else { return };
    if elsewhere {
        // Another file's turn is running: the request waits for this file's conversation, with
        // this file's selection, and the composer keeps what was typed there.
        if let Some(uid) = uid {
            let request = Composer { mentioned: selected_layers(app), ..Composer::from(prompt) };
            app.chat.queue_for(uid, request);
        }
        return;
    }
    app.chat.draft = prompt.to_string();
    if !app.chat.ready() {
        return;
    }
    if let Some(ctx) = ctx {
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

/// Each frame: finish a rename the model has answered, then tell the engine whether a model can
/// take a rename (`object.renameFromContent`): none connected, one that can't be asked without its
/// own tools, free, or busy with one already.
pub fn publish_model(app: &mut FigApp) {
    use figcraft_engine::agent::AgentModel;
    crate::rename_layers::poll(app);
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
