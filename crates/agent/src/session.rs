//! The agent loop: send the conversation, stream the answer, run the tools the model asks for on
//! the open window, feed the results back, and repeat until it stops asking for tools.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{ApiKind, Permission, Provider};
use crate::http::Http;
use crate::neutral::{Block, Message, Role};
use crate::{Invocation, ModelLimits, Step, Usage};

/// How many model steps one request may take before the loop stops (each step may run tools),
/// unless [`MAX_STEPS_ENV`] says otherwise.
pub const DEFAULT_MAX_STEPS: usize = 60;
/// The most steps [`MAX_STEPS_ENV`] can ask for, so a typo can't leave a turn running for ever.
pub const MAX_STEPS_CEILING: usize = 10_000;
/// The environment variable that sets the step limit (a whole number from 1 to
/// [`MAX_STEPS_CEILING`]; anything else keeps [`DEFAULT_MAX_STEPS`]).
pub const MAX_STEPS_ENV: &str = "FIGCRAFT_AGENT_MAX_STEPS";
/// Characters of conversation kept before the oldest tool output is shortened, per the model's
/// context window (about three characters a token, with room for the answer).
const CHARS_PER_TOKEN: usize = 3;
/// The most output a request asks for when the model reports a larger limit: room for a long
/// answer without giving most of the context window to it.
const OUTPUT_CAP: u32 = 32_768;
/// What one image counts as against the budget: providers scale an image down and charge it by
/// its pixels, about 1,600 tokens at most, however many bytes its encoding takes.
const IMAGE_CHARS: usize = 1_600 * CHARS_PER_TOKEN;
/// Maximum byte length of the formatted Details payload (`<command>\n<output>`).
pub const RAW_DETAILS_MAX_BYTES: usize = 8_192;
const OMIT_PREFIX: &str = "\n…[";
const OMIT_SUFFIX: &str = " bytes left out]…\n";

/// Tool output longer than this is clipped before the model sees it.
pub(crate) const TOOL_TEXT_MAX: usize = 60_000;
/// Characters of request the panel sizes what it attaches to, so a request also fits a model with
/// a small context window; a request longer than its model's budget is refused.
pub const MIN_REQUEST: usize = 60_000;
/// The name every command runs as in the app (its avatar, its comment signature).
pub const AGENT_NAME: &str = "FigCraft Agent";
/// What the agent is told when it is handed the canvas to check its own work.
pub(crate) const REVIEW_PROMPT: &str = "Automatic self-review: the canvas after your changes is attached. \
Compare it with what the user asked for. Fix anything wrong with the tools (overlap, clipping, \
spacing, hierarchy, contrast, text that does not fit). If it looks right, reply to the user in one \
or two sentences; do not take another screenshot for review.
";

/// What the worker tells the panel while a request runs.
pub enum ChatEvent {
    /// Streamed answer text.
    Text(String),
    /// A tool call started.
    ToolStart { id: String, name: String, args: Value },
    /// A tool call finished (`text` is the clipped output for Details; `summary` is the structured
    /// summary computed from the full output before clipping, when available).
    ToolEnd { id: String, name: String, ok: bool, title: String, text: String, summary: Option<StepSummary> },
    /// The agent wants to do something outside the canvas; `reply` takes the person's answer.
    Permission { id: String, name: String, args: Value, reason: String, reply: Sender<bool> },
    /// The call `id` stopped waiting for its Allow (its run ended, or no answer in time): its card goes.
    PermissionExpired { id: String },
    /// Assets the agent offers to export (Developer Mode): written only when the person confirms.
    ExportOffer(crate::readonly::Offer),
    /// Code a layer's `inspect.code` returned (Developer Mode), whole: shown as it is, however
    /// much of it the model was sent.
    Code { language: String, code: String },
    /// Tokens used so far.
    Usage(Usage),
    /// The request failed (network, provider, a bad answer).
    Error(String),
    /// The request is over. `stopped`: the person pressed Stop.
    Done { stopped: bool },
}

/// An agent bound to one window, with the conversation it has had so far.
pub struct Agent {
    pub provider: Provider,
    pub messages: Vec<Message>,
    http: Http,
    backend: crate::bridge::Remote,
    system: String,
    tools: Vec<Value>,
    /// The instructions and tools of a turn in Developer Mode ([`crate::readonly`]).
    read_system: String,
    read_tools: Vec<Value>,
    session: String,
    usage: Usage,
    /// 0: ask before file and network tools, 1: auto. Shared with the panel's toggle, so changing
    /// it mid-request applies to the next tool call.
    pub permission: Arc<AtomicU8>,
    /// Whether a turn that changed the canvas ends with the agent looking at it once.
    pub review: Arc<AtomicBool>,
    /// Developer Mode, shared with the panel: a turn started while it is set gets the read-only
    /// tools, and any other call is refused while it is set or the turn started with it.
    pub read_only: Arc<AtomicBool>,
    /// The running turn started in Developer Mode (shared with a command-line agent's endpoint).
    turn_read_only: Arc<AtomicBool>,
    /// Developer Mode for the request being made ([`Self::instructions`]): the turn started in it
    /// or the window is in it now, read once so its budget and body agree.
    request_read_only: bool,
    did_edit: bool,
    reviewed: bool,
    /// The panel's event stream, for tool calls a command-line agent makes over MCP (they arrive
    /// on another thread, outside [`run_turn`](Self::run_turn)'s `out`).
    pub sink: Option<Arc<dyn Fn(ChatEvent) + Send + Sync>>,
    /// Where a command-line agent runs (beside the saved chats); a temporary folder without one.
    pub workdir: Option<PathBuf>,
    /// The command-line agents' conversation (craft-agent): the program it runs, its session to
    /// resume and the endpoint that serves it FigCraft's tools.
    cli: craft_agent::Agent,
    /// The UI end of `cli`'s tool calls, until the first command-line turn starts the thread that
    /// answers them ([`crate::tools::serve`]).
    tool_bridge: Option<craft_agent::bridge::Bridge>,
    /// The skills `load_skill` answers from.
    pub skills: crate::skills::SkillBook,
    /// The limits the endpoint reports for the selected model, and the connection they were
    /// looked up for; the stored connection's values stand in where it reports none.
    limits: Option<LimitsLookup>,
    /// How many model steps one request may take through an API connection (a command-line agent
    /// runs its own loop). Read from [`MAX_STEPS_ENV`] when the agent is made.
    pub max_steps: usize,
}

/// The step limit `value` (the environment variable's text) asks for: a whole number from 1 to
/// [`MAX_STEPS_CEILING`] (larger ones are capped), else [`DEFAULT_MAX_STEPS`].
pub fn max_steps_from(value: Option<&str>) -> usize {
    match value.map(str::trim).filter(|v| !v.is_empty()) {
        None => DEFAULT_MAX_STEPS,
        Some(v) => match v.parse::<u64>() {
            Ok(0) => {
                log::warn!("{MAX_STEPS_ENV}=0 is not a step limit; using {DEFAULT_MAX_STEPS}");
                DEFAULT_MAX_STEPS
            }
            Ok(n) => usize::try_from(n).unwrap_or(MAX_STEPS_CEILING).min(MAX_STEPS_CEILING),
            // Digits too many for a u64 are still a large number: cap it rather than ignore it.
            Err(_) if v.bytes().all(|b| b.is_ascii_digit()) => MAX_STEPS_CEILING,
            Err(_) => {
                log::warn!("{MAX_STEPS_ENV}={v:?} is not a whole number; using {DEFAULT_MAX_STEPS}");
                DEFAULT_MAX_STEPS
            }
        },
    }
}

/// The step limit the environment sets, or [`DEFAULT_MAX_STEPS`].
fn max_steps_from_env() -> usize {
    max_steps_from(std::env::var(MAX_STEPS_ENV).ok().as_deref())
}

impl Agent {
    pub fn new(provider: Provider, backend: crate::bridge::Remote) -> Self {
        let mut tools = figcraft_mcp::tool_definitions();
        tools.push(crate::skills::tool_definition());
        tools.push(crate::brief::tool_definition());
        let read_tools = crate::readonly::tool_definitions(&tools);
        let session = format!("figcraft-{}", now_id());
        // The thread that answers it waits for the window itself, so the remote needs no wake.
        let (tool_bridge, tool_remote) = craft_agent::bridge::pair(Arc::new(|| {}));
        let cli = craft_agent::Agent::new(cli_connection(&provider), Arc::new(crate::tools::FigContext), tool_remote);
        Self {
            provider,
            messages: Vec::new(),
            http: Http::new(),
            backend,
            system: system_prompt(),
            tools,
            read_system: format!("{}\n\n---\n{}", system_prompt(), crate::readonly::NOTE),
            read_tools,
            session,
            usage: Usage::default(),
            permission: Arc::new(AtomicU8::new(0)),
            review: Arc::new(AtomicBool::new(true)),
            read_only: Arc::new(AtomicBool::new(false)),
            turn_read_only: Arc::new(AtomicBool::new(false)),
            request_read_only: false,
            did_edit: false,
            reviewed: false,
            sink: None,
            workdir: None,
            cli,
            tool_bridge: Some(tool_bridge),
            skills: Arc::new(std::sync::RwLock::new(crate::skills::builtins())),
            limits: None,
            max_steps: max_steps_from_env(),
        }
    }

    /// Switch the model or the connection. A command-line agent's conversation lives in that
    /// program, so moving to another one starts a new conversation there.
    pub fn set_provider(&mut self, provider: Provider) {
        if provider.kind.cli_kind().is_some() {
            self.cli.set_connection(cli_connection(&provider));
        } else {
            self.cli.set_resume(None);
        }
        self.provider = provider;
    }

    /// The permission the panel's toggle holds now.
    fn permission(&self) -> Permission {
        if self.permission.load(Ordering::Relaxed) == 1 { Permission::Auto } else { Permission::AskFiles }
    }

    pub fn usage(&self) -> Usage {
        self.usage
    }

    /// Forget the conversation (a new chat), keeping the provider and tools.
    pub fn clear(&mut self) {
        self.messages.clear();
        self.usage = Usage::default();
        self.cli.clear();
    }

    /// Run one request to completion. Reports everything through `out`; returns the error the
    /// panel shows as a failed turn (the loop's own stops are not errors).
    pub fn run_turn(&mut self, text: &str, context: Option<String>, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Result<(), String> {
        self.run_turn_with(text, context, Vec::new(), out, cancel)
    }

    /// [`run_turn`](Self::run_turn) with images the person attached.
    pub fn run_turn_with(
        &mut self,
        text: &str,
        context: Option<String>,
        images: Vec<crate::neutral::Image>,
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let read_only = self.read_only.load(Ordering::Relaxed);
        self.run_turn_as(text, context, images, read_only, out, cancel)
    }

    /// [`run_turn_with`](Self::run_turn_with) for a turn that reads only (`read_only`: sent in
    /// Developer Mode) or not, as decided when it was sent, not by the live flag now.
    pub fn run_turn_as(
        &mut self,
        text: &str,
        context: Option<String>,
        images: Vec<crate::neutral::Image>,
        read_only: bool,
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let context = context.filter(|c| !c.trim().is_empty());
        self.turn_read_only.store(read_only, Ordering::Relaxed);
        self.request_read_only = self.reading_only();
        if self.provider.kind.is_cli() {
            let prompt = context.map_or_else(|| text.to_string(), |c| format!("{c}\n\n{text}"));
            return self.run_cli_turn(&prompt, &images, out, cancel);
        }
        // The attached context in a block of its own, so it can be shortened later and the
        // person's words kept.
        let mut message = Message { role: Role::User, blocks: context.map(Block::Context).into_iter().collect() };
        message.blocks.push(Block::Text(text.to_string()));
        // A model that reads no images is told what was left out rather than failing the request.
        if self.provider.vision {
            message.blocks.extend(images.into_iter().map(Block::Image));
        } else if !images.is_empty() {
            message.blocks.push(Block::Text(format!("[{} attached image(s) left out: this model does not read images]", images.len())));
        }
        self.messages.push(message);
        self.did_edit = false;
        self.reviewed = false;
        if !self.look_up_limits(cancel) {
            out(ChatEvent::Done { stopped: true });
            return Ok(());
        }
        if self.budget() == 0 {
            self.messages.pop();
            return Err(format!(
                "the model's context window ({} tokens) leaves no room for a request beside the agent's instructions and its answer; choose a model with a larger window",
                self.context_window()
            ));
        }
        // Checked on a shortened copy first: a refused request leaves the conversation as it was.
        // The attached context can be clipped to fit, so only the person's words and images count
        // here.
        let asked = self.messages.last().map_or(0, |m| {
            let context: usize = m.blocks.iter().map(|b| if let Block::Context(c) = b { c.len() } else { 0 }).sum();
            message_chars(m) - context
        });
        if asked > self.budget() {
            self.messages.pop();
            return Err("this request is too large for the model's context window; attach fewer or smaller images, or shorten it".into());
        }
        if let Err(e) = self.sendable() {
            self.messages.pop();
            return Err(e);
        }
        self.trim();

        let max_steps = self.max_steps.max(1);
        for _step in 0..max_steps {
            if cancel.load(Ordering::Relaxed) {
                out(ChatEvent::Done { stopped: true });
                return Ok(());
            }
            let step = match self.stream(out, cancel) {
                Ok(step) => step,
                Err(e) if e == "stopped" => {
                    out(ChatEvent::Done { stopped: true });
                    return Ok(());
                }
                Err(e) => return Err(e),
            };
            let mut blocks = Vec::new();
            if !step.text.is_empty() {
                blocks.push(Block::Text(step.text.clone()));
            }
            // An answer cut off at the output limit may end inside a tool call's arguments: keep
            // its text, run none of its calls, and say so.
            if matches!(step.stop.as_str(), "length" | "max_tokens") {
                if !blocks.is_empty() {
                    self.messages.push(Message { role: Role::Assistant, blocks });
                }
                return Err("the answer hit the model's output limit before it finished; ask the agent to continue".into());
            }
            for call in &step.calls {
                blocks.push(Block::ToolCall { id: call.id.clone(), name: call.name.clone(), args: call.args.clone() });
            }
            if !blocks.is_empty() {
                self.messages.push(Message { role: Role::Assistant, blocks });
            }
            if step.calls.is_empty() {
                // One look at the canvas after a turn that changed it, when the model can see.
                if self.review.load(Ordering::Relaxed) && self.provider.vision && self.did_edit && !self.reviewed {
                    self.reviewed = true;
                    if self.review_once(out, cancel) {
                        continue;
                    }
                }
                out(ChatEvent::Usage(self.usage));
                out(ChatEvent::Done { stopped: false });
                return Ok(());
            }
            let mut results = Vec::new();
            let mut stopped = false;
            for call in step.calls {
                // Every call gets a result, run or not: a call without one fails the next request.
                if stopped || cancel.load(Ordering::Relaxed) {
                    stopped = true;
                    results.push(Block::ToolResult {
                        id: call.id,
                        name: call.name,
                        ok: false,
                        text: "Not run: the user stopped the agent".into(),
                        images: vec![],
                    });
                    continue;
                }
                let outcome = self.run_tool(call, out, cancel);
                results.push(outcome);
            }
            self.messages.push(Message { role: Role::User, blocks: results });
            if stopped {
                out(ChatEvent::Done { stopped: true });
                return Ok(());
            }
            self.trim();
        }
        out(ChatEvent::Done { stopped: false });
        Err(format!("the agent stopped after {max_steps} steps without finishing; ask it to continue (set {MAX_STEPS_ENV} for a higher limit)"))
    }

    /// Start the thread that answers the command-line agent's tool calls, once. A failed start
    /// keeps the bridge, so the next turn tries again.
    fn serve_tools(&mut self) -> Result<(), String> {
        if self.tool_bridge.is_none() {
            return Ok(());
        }
        let slot = Arc::new(std::sync::Mutex::new(self.tool_bridge.take()));
        let (theirs, remote) = (slot.clone(), self.backend.clone());
        let started = std::thread::Builder::new().name("figcraft-agent-tools".into()).spawn(move || {
            let bridge = theirs.lock().ok().and_then(|mut b| b.take());
            if let Some(bridge) = bridge {
                crate::tools::serve(bridge, remote);
            }
        });
        match started {
            Ok(_) => Ok(()),
            Err(e) => {
                self.tool_bridge = slot.lock().ok().and_then(|mut b| b.take());
                Err(format!("can't serve FigCraft's tools: {e}"))
            }
        }
    }

    /// One turn through an installed command-line agent: craft-agent starts the program, which
    /// runs its own loop and calls FigCraft's tools over MCP; the tool cards reach the panel from
    /// the MCP side.
    fn run_cli_turn(
        &mut self,
        prompt: &str,
        images: &[crate::neutral::Image],
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        let sink = self.sink.clone().ok_or_else(|| "the agent has no panel to report to".to_string())?;
        self.serve_tools()?;
        // The panel's switches and skills are the same for both kinds of connection.
        self.cli.permission = self.permission.clone();
        self.cli.review = self.review.clone();
        self.cli.read_only = self.read_only.clone();
        self.cli.skills = self.skills.clone();
        self.cli.workdir = self.workdir.clone();
        self.cli.sink = Some(Arc::new(move |event| {
            if let Some(event) = from_cli(event) {
                sink(event);
            }
        }));
        self.cli.set_connection(cli_connection(&self.provider));
        // One count of tokens for the conversation, whichever connection used them.
        self.cli.set_usage(craft_agent::Usage { input: self.usage.input, output: self.usage.output });
        let images: Vec<craft_agent::Image> = images.iter().map(|i| craft_agent::Image { mime: i.mime.clone(), data: i.data.clone() }).collect();
        let read_only = self.turn_read_only.load(Ordering::Relaxed);
        let forward = |event| {
            if let Some(event) = from_cli(event) {
                out(event);
            }
        };
        let ran = self.cli.run_turn(prompt, None, &images, read_only, &forward, cancel);
        let used = self.cli.usage();
        self.usage = Usage { input: used.input, output: used.output };
        out(ChatEvent::Done { stopped: ran? });
        Ok(())
    }

    fn stream(&mut self, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Result<Step, String> {
        // One mode for this request's budget, instructions and tools, as the window is now.
        self.request_read_only = self.reading_only();
        let mut on_text = |t: &str| {
            out(ChatEvent::Text(t.to_string()));
        };
        let messages = self.sendable()?;
        // Sized by the model's own limits where its endpoint reports them.
        let provider = self.sized_provider();
        let (system, tools) = self.instructions();
        let result = match self.provider.kind {
            ApiKind::OpenAiCompletions => crate::openai::stream(&self.http, &provider, system, &messages, tools, &self.session, &mut on_text, cancel),
            ApiKind::AnthropicMessages => {
                crate::anthropic::stream(&self.http, &provider, system, &messages, tools, &self.session, &mut on_text, cancel)
            }
            ApiKind::ClaudeCode | ApiKind::Codex | ApiKind::OpenCode => Err("a command-line agent runs its own loop".to_string()),
        };
        drop(messages);
        if let Ok(step) = &result {
            self.usage.input = self.usage.input.saturating_add(step.usage.input);
            self.usage.output = self.usage.output.saturating_add(step.usage.output);
            out(ChatEvent::Usage(self.usage));
        }
        result
    }

    fn run_tool(&mut self, call: Invocation, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Block {
        out(ChatEvent::ToolStart { id: call.id.clone(), name: call.name.clone(), args: call.args.clone() });
        let denied = |reason: String| Block::ToolResult {
            id: call.id.clone(),
            name: call.name.clone(),
            ok: false,
            text: format!("Not run: {reason}"),
            images: vec![],
        };
        if call.args.is_null() {
            return denied("the model sent arguments that are not valid JSON; try again".into());
        }
        if self.reading_only()
            && let Some(reason) = crate::readonly::refusal(&call.name, &call.args)
        {
            out(ChatEvent::ToolEnd {
                id: call.id.clone(),
                name: call.name.clone(),
                ok: false,
                title: tool_title(&call.name, &call.args),
                text: summarize(&reason),
                summary: None,
            });
            return denied(reason);
        }
        if call.name == crate::readonly::OFFER_TOOL {
            let (result, offer) = crate::readonly::offer(&mut self.backend, &call.args);
            let text = crate::neutral::tool_output(&result).0;
            let title = tool_title(&call.name, &call.args);
            let ok = !result.is_error;
            let summary = Some(step_summary(&title, &text, ok));
            let details = clip_tool_end_details(&call.name, &text);
            out(ChatEvent::ToolEnd { id: call.id.clone(), name: call.name.clone(), ok, title, text: details, summary });
            if !offer.assets.is_empty() {
                out(ChatEvent::ExportOffer(offer));
            }
            return Block::ToolResult { id: call.id, name: call.name, ok, text, images: vec![] };
        }
        if call.name == crate::brief::TOOL_NAME {
            let (text, ok) = crate::brief::call(&mut self.backend, &call.args);
            if ok && (call.args.get("spec").is_some() || call.args.get("brief").is_some()) {
                self.did_edit = true;
            }
            let title = tool_title(&call.name, &call.args);
            let summary = Some(step_summary(&title, &text, ok));
            let details = clip_tool_end_details(&call.name, &text);
            out(ChatEvent::ToolEnd { id: call.id.clone(), name: call.name.clone(), ok, title, text: details, summary });
            return Block::ToolResult { id: call.id, name: call.name, ok, text, images: vec![] };
        }
        if call.name == crate::skills::TOOL_NAME {
            let (text, ok) = crate::skills::call(&self.skills, &call.args);
            let title = tool_title(&call.name, &call.args);
            let summary = Some(step_summary(&title, &text, ok));
            let details = clip_tool_end_details(&call.name, &text);
            out(ChatEvent::ToolEnd { id: call.id.clone(), name: call.name.clone(), ok, title, text: details, summary });
            return Block::ToolResult { id: call.id, name: call.name, ok, text, images: vec![] };
        }
        if let Some(reason) = approval(&call.name, &call.args)
            && self.permission() == Permission::AskFiles
        {
            let (tx, rx) = std::sync::mpsc::channel();
            out(ChatEvent::Permission { id: call.id.clone(), name: call.name.clone(), args: call.args.clone(), reason: reason.clone(), reply: tx });
            let allowed = rx.recv_timeout(std::time::Duration::from_secs(600)).unwrap_or_else(|e| {
                log::warn!("no answer to the permission request: {e}");
                false
            });
            if !allowed {
                let result = denied(format!("the user denied this action ({reason})"));
                out(ChatEvent::ToolEnd {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    ok: false,
                    title: tool_title(&call.name, &call.args),
                    text: "Denied by the user".into(),
                    summary: None,
                });
                return result;
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return denied("the user stopped the agent".into());
        }
        let result = if call.name == crate::readonly::READ_TOOL {
            crate::readonly::read(&mut self.backend, &call.args)
        } else {
            figcraft_mcp::call_tool(&mut self.backend, &call.name, &call.args)
        };
        if !result.is_error && mutating(&call.name, &call.args) {
            self.did_edit = true;
        }
        let (text, mut images) = crate::neutral::tool_output(&result);
        // A model that does not read images gets the text alone: sending one would fail the
        // whole request (some endpoints reject it).
        if !self.provider.vision {
            images.clear();
        }
        let title = tool_title(&call.name, &call.args);
        let ok = !result.is_error;
        // Compute the structured summary and Details payload from the full result before clipping for the model.
        let summary = Some(step_summary(&title, &text, ok));
        let details = clip_tool_end_details(canonical_tool_id(&call.name, &call.args), &text);
        let text = crate::neutral::clip(&text, TOOL_TEXT_MAX);
        out(ChatEvent::ToolEnd { id: call.id.clone(), name: call.name.clone(), ok, title, text: details, summary });
        // The person gets the code whole; the model only what fits.
        if let Some((language, code)) = crate::readonly::shown_code(&call.name, &call.args, &result) {
            out(ChatEvent::Code { language, code });
        }
        Block::ToolResult { id: call.id, name: call.name, ok: !result.is_error, text, images }
    }

    /// Capture the page and hand it back to the model for one review pass. `true` when the image
    /// is now in the conversation (the loop continues); `false` when there is nothing to see.
    fn review_once(&mut self, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> bool {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        match self.look(out) {
            Some(image) => {
                self.messages.push(Message { role: Role::User, blocks: vec![Block::Text(REVIEW_PROMPT.into()), Block::Image(image)] });
                true
            }
            None => false,
        }
    }

    /// Capture the page for a review, shown as a step in the panel.
    fn look(&mut self, out: &dyn Fn(ChatEvent)) -> Option<crate::neutral::Image> {
        let id = "self-review".to_string();
        out(ChatEvent::ToolStart { id: id.clone(), name: "screenshot".into(), args: json!({}) });
        let result = figcraft_mcp::call_tool(&mut self.backend, "screenshot", &json!({}));
        let (text, images) = crate::neutral::tool_output(&result);
        let image = images.into_iter().next().filter(|_| !result.is_error);
        let ok = image.is_some();
        let summary = Some(step_summary("screenshot", &text, ok));
        out(ChatEvent::ToolEnd {
            id,
            name: "screenshot".into(),
            ok,
            title: "Checking the result".into(),
            text: clip_tool_end_details("screenshot", &text),
            summary,
        });
        image
    }

    /// Save the model's conversation beside the document's chat.
    pub fn save_history(&self, path: &Path) -> Result<(), String> {
        let resume = self.cli.resume();
        let cli_kind = resume.as_ref().map(|r| ApiKind::from(r.kind));
        let cli_read_only = resume.as_ref().and_then(|r| r.read_only);
        let cli_session = resume.map(|r| r.session);
        let file = ContextFile { version: 1, messages: self.messages.clone(), usage: self.usage, cli_kind, cli_session, cli_read_only };
        let bytes = serde_json::to_vec(&file).map_err(|e| format!("can't encode the conversation: {e}"))?;
        crate::config::write_private(path, &bytes)
    }

    /// Read back a conversation saved by [`save_history`](Self::save_history).
    pub fn load_history(&mut self, path: &Path) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| format!("can't read the conversation: {}", e.kind()))?;
        let file: ContextFile = serde_json::from_slice(&bytes).map_err(|e| format!("the conversation file is damaged: {e}"))?;
        if file.version != 1 {
            return Err("the conversation file was saved by another version".to_string());
        }
        self.messages = file.messages;
        self.usage = file.usage;
        let resume = file.cli_kind.and_then(ApiKind::cli_kind).zip(file.cli_session);
        self.cli.set_resume(resume.map(|(kind, session)| craft_agent::Resume::new(kind, session, file.cli_read_only)));
        // Not trimmed here: the next request trims it once the model's own limits are known, so
        // a conversation the model has room for keeps its older steps.
        Ok(())
    }

    /// Shorten the oldest tool output when the conversation grows past what the model's context
    /// window takes, so a long session keeps its shape without resending megabytes. Only once the
    /// model's limits are known: sized by the connection's stored values after a failed lookup,
    /// the conversation keeps its steps and each request sends a shortened copy instead
    /// ([`sendable`](Self::sendable)), so a later lookup can still use all of it.
    fn trim(&mut self) {
        // A text-only model's requests leave the images out: they must not cost the saved
        // conversation its text, so its requests are shortened on a copy only.
        if self.limits_confirmed() && self.provider.vision {
            let budget = self.budget();
            trim_messages(&mut self.messages, budget);
        }
    }

    /// The conversation as the next request sends it: within the budget (shortened on a copy, the
    /// conversation itself is not changed), without images for a model that reads none. Refused
    /// when even the shortened conversation does not fit (the last steps are kept whole).
    fn sendable(&self) -> Result<std::borrow::Cow<'_, [Message]>, String> {
        let budget = self.budget();
        // A model that reads no images gets none, also from earlier in the conversation (a chat
        // begun on another connection); the saved conversation keeps them. Left out before
        // sizing, so images never sent cost no text.
        let mut messages = if self.provider.vision {
            std::borrow::Cow::Borrowed(self.messages.as_slice())
        } else {
            std::borrow::Cow::Owned(without_images(&self.messages))
        };
        if messages.iter().map(message_chars).sum::<usize>() > budget {
            trim_messages(messages.to_mut(), budget);
        }
        if messages.iter().map(message_chars).sum::<usize>() > budget {
            return Err("the conversation is too large for the model's context window, even with older tool output left out; start a new chat or ask for less at once".into());
        }
        Ok(messages)
    }

    /// Whether the selected model's limits were read from its endpoint (or it answered that it
    /// lists none), rather than standing in for a failed lookup.
    fn limits_confirmed(&self) -> bool {
        matches!(&self.limits, Some(known) if known.connection == connection_id(&self.provider) && known.failed_at.is_none())
    }

    /// Characters of conversation the model's context window takes, with room for the answer.
    fn budget(&self) -> usize {
        budget_chars(self.context_window(), self.output_limit(), self.overhead())
    }

    /// The instructions and tools the next request sends: the read-only ones while Developer Mode
    /// holds ([`Self::reading_only`], taken once per request).
    fn instructions(&self) -> (&str, &[Value]) {
        if self.request_read_only { (self.read_system.as_str(), self.read_tools.as_slice()) } else { (self.system.as_str(), self.tools.as_slice()) }
    }

    /// Developer Mode holds for this call: the turn started in it, or the person turned it on since.
    fn reading_only(&self) -> bool {
        self.turn_read_only.load(Ordering::Relaxed) || self.read_only.load(Ordering::Relaxed)
    }

    /// Characters every API request carries besides the conversation: the instructions and the
    /// tool definitions.
    fn overhead(&self) -> usize {
        let (system, tools) = self.instructions();
        system.len() + serde_json::to_string(tools).map_or(0, |t| t.len())
    }

    /// Ask the endpoint for the selected model's limits, once per connection (dialect, endpoint,
    /// key and model). A failed lookup, or one that takes longer than [`LIMITS_DEADLINE`], leaves
    /// the stored connection's values in use and is tried again after [`LIMITS_RETRY`]. Returns
    /// false when Stop was pressed while waiting (nothing is recorded then).
    fn look_up_limits(&mut self, cancel: &AtomicBool) -> bool {
        let now = std::time::Instant::now();
        if !self.needs_lookup(now) {
            return true;
        }
        // On its own thread so Stop is not held up by a slow endpoint; a late answer is dropped.
        let provider = self.provider.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::model_limits(&Http::with_deadline(LIMITS_DEADLINE), &provider));
        });
        let result = loop {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(result) => break result,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if now.elapsed() < LIMITS_DEADLINE => {}
                Err(_) => break Err("no answer in time".to_string()),
            }
        };
        self.record_limits(now, result);
        true
    }

    /// [`look_up_limits`](Self::look_up_limits) with the clock and the endpoint given.
    #[cfg(test)]
    fn look_up_limits_with(&mut self, now: std::time::Instant, fetch: impl FnOnce(&Http, &Provider) -> Result<ModelLimits, String>) {
        if self.needs_lookup(now) {
            let result = fetch(&self.http, &self.provider);
            self.record_limits(now, result);
        }
    }

    /// Whether the current connection's limits are unknown, or a failed lookup is due again.
    fn needs_lookup(&self, now: std::time::Instant) -> bool {
        !matches!(&self.limits, Some(known) if known.connection == connection_id(&self.provider)
            && known.failed_at.is_none_or(|at| now.saturating_duration_since(at) < LIMITS_RETRY))
    }

    fn record_limits(&mut self, now: std::time::Instant, result: Result<ModelLimits, String>) {
        let connection = connection_id(&self.provider);
        self.limits = Some(match result {
            Ok(limits) => LimitsLookup { connection, limits, failed_at: None },
            // The error may quote the endpoint's answer: it is not logged.
            Err(_) => {
                log::info!("the model's limits could not be read from its endpoint; using the connection's for now");
                LimitsLookup { connection, limits: ModelLimits::default(), failed_at: Some(now) }
            }
        });
    }

    /// The limits looked up for the current connection, if any.
    fn reported(&self) -> ModelLimits {
        match &self.limits {
            Some(known) if known.connection == connection_id(&self.provider) => known.limits,
            _ => ModelLimits::default(),
        }
    }

    /// The model's context window in tokens: what its endpoint reports, else the connection's.
    fn context_window(&self) -> u32 {
        self.reported().context_window.unwrap_or(self.provider.context_window)
    }

    /// The most output tokens a request asks for: the model's reported limit up to
    /// [`OUTPUT_CAP`] (or the connection's value where that is set higher), else the connection's;
    /// never more than half the context window, nor half of what the instructions and tools
    /// leave of it, so the request keeps room.
    fn output_limit(&self) -> u32 {
        output_limit(&self.provider, self.reported(), self.overhead())
    }

    /// The connection with the limits a request is sized by.
    fn sized_provider(&self) -> Provider {
        sized(&self.provider, self.reported(), self.overhead())
    }
}

/// The most output tokens a request on `provider` asks for, with `reported` the limits its
/// endpoint gave for the model and `overhead` the characters every request carries besides its
/// messages: see [`Agent::output_limit`].
fn output_limit(provider: &Provider, reported: ModelLimits, overhead: usize) -> u32 {
    let wanted = match reported.max_output {
        Some(reported) => reported.min(provider.max_tokens.max(OUTPUT_CAP)),
        None => provider.max_tokens,
    };
    // At most half of what the instructions and tools leave, so a small window keeps room for
    // the request.
    let fixed = u32::try_from(overhead / CHARS_PER_TOKEN).unwrap_or(u32::MAX);
    let window = reported.context_window.unwrap_or(provider.context_window);
    wanted.min(window / 2).min(window.saturating_sub(fixed) / 2).max(1)
}

/// `provider` with the limits a request is sized by: the context window its endpoint reported
/// for the model (else the connection's) and the output limit [`output_limit`] gives, which the
/// request also asks for where the endpoint reported one.
pub(crate) fn sized(provider: &Provider, reported: ModelLimits, overhead: usize) -> Provider {
    let mut sized = provider.clone();
    sized.context_window = reported.context_window.unwrap_or(provider.context_window);
    sized.max_tokens = output_limit(provider, reported, overhead);
    sized.output_limit = reported.max_output.map(|_| sized.max_tokens);
    sized
}

/// How long a failed lookup of the model's limits stands before the next request tries again.
const LIMITS_RETRY: std::time::Duration = std::time::Duration::from_secs(60);
/// How long a request waits for the model's limits before going on with the connection's.
pub(crate) const LIMITS_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// What the endpoint reported for one connection, or when asking it failed.
struct LimitsLookup {
    connection: u64,
    limits: ModelLimits,
    failed_at: Option<std::time::Instant>,
}

/// Names a connection for [`LimitsLookup`] without keeping a second copy of its key.
fn connection_id(p: &Provider) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (p.kind as u8, p.base_url.trim_end_matches('/'), p.api_key.trim(), p.model.trim()).hash(&mut h);
    h.finish()
}

/// Characters of conversation a context window of `window` tokens takes beside `overhead`
/// characters every request carries (the instructions and tool definitions), leaving room for an
/// answer of `output` tokens (and at least 24,000 characters where half the window has them), up
/// to 800,000. A window too small for any request gives 0.
fn budget_chars(window: u32, output: u32, overhead: usize) -> usize {
    let window = (window as usize).saturating_mul(CHARS_PER_TOKEN);
    let room = (output as usize).saturating_mul(CHARS_PER_TOKEN).max(24_000.min(window / 2));
    window.saturating_sub(room).saturating_sub(overhead).min(800_000)
}

/// The conversation without its images, for a model that reads none; each left-out image is named
/// so the model knows something was there.
fn without_images(messages: &[Message]) -> Vec<Message> {
    messages
        .iter()
        .map(|m| {
            let mut blocks = Vec::with_capacity(m.blocks.len());
            for b in &m.blocks {
                match b {
                    Block::Image(_) => blocks.push(Block::Text("[an image left out: this model does not read images]".into())),
                    Block::ToolResult { id, name, ok, text, images } if !images.is_empty() => blocks.push(Block::ToolResult {
                        id: id.clone(),
                        name: name.clone(),
                        ok: *ok,
                        text: format!("{text}\n[{} image(s) left out: this model does not read images]", images.len()),
                        images: vec![],
                    }),
                    other => blocks.push(other.clone()),
                }
            }
            Message { role: m.role, blocks }
        })
        .collect()
}

/// Shorten the oldest messages until the conversation fits `budget`, keeping the last eight
/// messages whole where it can: the recent steps are what the model is working from. First old
/// tool output, attached context and images go, then long old text, then the end of recent tool
/// output and attached context; messages stay, so every tool call keeps its result.
fn trim_messages(messages: &mut [Message], budget: usize) {
    let keep = messages.len().saturating_sub(8);
    let mut total: usize = messages.iter().map(message_chars).sum();
    for pass in 0..2 {
        let mut i = 0;
        while total > budget && i < keep {
            let before = message_chars(&messages[i]);
            for block in &mut messages[i].blocks {
                match block {
                    Block::ToolResult { text, images, .. } if pass == 0 => {
                        if text.len() > 200 {
                            *text = "[older tool output left out]".to_string();
                        }
                        images.clear();
                    }
                    Block::Context(t) if pass == 0 && t.len() > 200 => *t = "[older design context left out]".to_string(),
                    Block::Image(_) if pass == 0 => *block = Block::Text("[older image left out]".into()),
                    Block::Text(t) if pass == 1 && t.len() > 2_000 => *t = "[older message shortened]".to_string(),
                    _ => {}
                }
            }
            let after = message_chars(&messages[i]);
            total = total.saturating_sub(before.saturating_sub(after));
            i += 1;
        }
    }
    // Still too long: recent tool output and attached context (several large results in one
    // step, the design context of each request) are clipped, oldest first, by what does not fit;
    // each keeps its start, and the person's own words stay whole.
    const NOTE: &str = "\n[clipped to fit the model's context window]";
    for block in messages[keep..].iter_mut().flat_map(|m| m.blocks.iter_mut()) {
        if total <= budget {
            break;
        }
        let over = total - budget;
        let (text, optional) = match block {
            Block::ToolResult { text, .. } => (text, false),
            Block::Context(text) => (text, true),
            _ => continue,
        };
        let before = text.len();
        if optional && before.saturating_sub(over) < 200 + NOTE.len() && before > CONTEXT_LEFT_OUT.len() {
            // No room even for its start: attached context is optional, so it goes.
            *text = CONTEXT_LEFT_OUT.to_string();
        } else if before > 200 + NOTE.len() {
            let mut end = before.saturating_sub(over + NOTE.len()).max(200);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            text.push_str(NOTE);
        }
        total = total.saturating_sub(before.saturating_sub(text.len()));
    }
}

/// The program and model a command-line connection runs (Claude Code for an API connection, which
/// runs no program).
fn cli_connection(provider: &Provider) -> craft_agent::Connection {
    craft_agent::Connection::new(provider.kind.cli_kind().unwrap_or_default(), provider.model.clone())
}

/// A craft-agent event as the panel takes it.
pub(crate) fn from_cli(event: craft_agent::ChatEvent) -> Option<ChatEvent> {
    use craft_agent::ChatEvent as Cli;
    Some(match event {
        Cli::Text(t) => ChatEvent::Text(t),
        Cli::ToolStart { id, name, args } => ChatEvent::ToolStart { id, name, args },
        Cli::ToolEnd { id, name, ok, title, text } => ChatEvent::ToolEnd { id, name, ok, title, text, summary: None },
        Cli::Permission { id, name, args, reason, reply } => ChatEvent::Permission { id, name, args, reason, reply },
        Cli::PermissionExpired { id } => ChatEvent::PermissionExpired { id },
        Cli::Shown(craft_agent::Shown::Code { language, code }) => ChatEvent::Code { language, code },
        Cli::Shown(craft_agent::Shown::App(card)) => ChatEvent::ExportOffer(serde_json::from_value(card).ok()?),
        Cli::Usage(u) => ChatEvent::Usage(Usage { input: u.input, output: u.output }),
        Cli::Error(e) => ChatEvent::Error(e),
        Cli::Done { stopped } => ChatEvent::Done { stopped },
        _ => return None,
    })
}

/// What attached context becomes when there is no room left for any of it.
const CONTEXT_LEFT_OUT: &str = "[design context left out: no room]";

#[derive(Serialize, Deserialize)]
struct ContextFile {
    version: u32,
    messages: Vec<Message>,
    usage: Usage,
    /// A command-line agent's conversation id, resumed on the next turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_kind: Option<ApiKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_session: Option<String>,
    /// Whether its last turn read only (Developer Mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli_read_only: Option<bool>,
}

/// Whether a tool call can change what the canvas looks like (so a look at it is worth a review).
pub(crate) fn mutating(name: &str, args: &Value) -> bool {
    match name {
        "create_node" | "set_properties" | "batch" | "undo" | "redo" => true,
        crate::brief::TOOL_NAME => args.get("spec").is_some() || args.get("brief").is_some(),
        "run_command" => {
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("");
            !(cmd.starts_with("inspect.")
                || cmd.starts_with("variable.list")
                || cmd.starts_with("style.list")
                || cmd == "design.audit"
                || cmd == "design.assert"
                || cmd == "design.rules"
                || cmd == "node.find"
                || cmd == "comment.list"
                || cmd == "text.fonts"
                || cmd == "text.missingFonts"
                || cmd == "text.usedFonts"
                || cmd == "image.presets"
                || cmd == "list_commands")
        }
        _ => false,
    }
}

fn message_chars(m: &Message) -> usize {
    m.blocks
        .iter()
        .map(|b| match b {
            Block::Text(t) | Block::Context(t) => t.len(),
            Block::Image(_) => IMAGE_CHARS,
            Block::ToolCall { name, args, .. } => name.len() + args.to_string().len(),
            Block::ToolResult { text, images, .. } => text.len() + images.len() * IMAGE_CHARS,
        })
        .sum()
}

pub(crate) fn summarize(text: &str) -> String {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let mut s: String = first.chars().take(160).collect();
    if first.chars().count() > 160 {
        s.push('…');
    }
    s
}

/// The card's title: the tool's own name plus what it acted on.
pub(crate) fn tool_title(name: &str, args: &Value) -> String {
    if name == crate::skills::TOOL_NAME {
        return format!("Skill: {}", args.get("name").and_then(Value::as_str).unwrap_or(""));
    }
    if name == crate::brief::TOOL_NAME {
        return if args.get("skip").is_some() {
            "Design system: keep whether this file goes without one".into()
        } else if args.get("spec").is_some() || args.get("brief").is_some() {
            "Design system: make the 00 · Design System page".into()
        } else {
            "Design system: read the 00 · Design System page".into()
        };
    }
    if (name == "run_command" || name == crate::readonly::READ_TOOL)
        && let Some(cmd) = args.get("command").and_then(Value::as_str)
    {
        return cmd.to_string();
    }
    name.to_string()
}

/// Structured human-readable title for a tool step, keeping template arguments separate so the UI
/// can translate every variant through its string catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepTitle {
    ReadComments,
    AddedComment,
    RepliedToComment,
    ResolvedComment,
    ReopenedComment,
    DeletedComment,
    CheckedFilteredCommands(String),
    CheckedAvailableCommands,
    InspectedLayerById(u64),
    InspectedLayer,
    InspectedDocument,
    ReadDesignContext,
    ReadDesignDocuments,
    TookScreenshot,
    CreatedLayerNamed { kind: String, name: String },
    CreatedLayer { kind: String },
    UpdatedLayerProperties,
    DeletedLayer,
    MovedLayer,
    BatchCommands(usize),
    Batch,
    ListedAvailableFonts,
    ReadStyles,
    ReadVariables,
    SwitchedPage,
    AddedPage,
    RanDesignAudit,
    AppliedDesignFixes,
    PreviewedDesignFixes,
    DesignFixes,
    UpdatedDesignReviewSettings,
    UndidChange,
    RedidChange,
    Undo,
    Redo,
    CheckingResult,
    ExportedSelection,
    ExportedAssets,
    ListedAssets,
    LoadedSkillNamed(String),
    LoadedSkill,
    DesignSystemSkip,
    DesignSystemCreate,
    DesignSystemRead,
    Raw(String),
}

impl StepTitle {
    /// Adjust a step title once its outcome is known so no-op undo/redo and incomplete,
    /// previewed, or unconfirmed `design.fix` calls do not claim applied changes.
    pub fn for_outcome(self, summary: &StepSummary) -> Self {
        match (&self, summary) {
            (Self::UndidChange, StepSummary::NothingToUndo) => Self::Undo,
            (Self::RedidChange, StepSummary::NothingToRedo) => Self::Redo,
            (Self::AppliedDesignFixes | Self::PreviewedDesignFixes, StepSummary::DesignFixesPreview(_)) => Self::PreviewedDesignFixes,
            (Self::AppliedDesignFixes | Self::PreviewedDesignFixes, StepSummary::DesignFixesApplied(n)) if *n > 0 => Self::AppliedDesignFixes,
            (Self::AppliedDesignFixes | Self::PreviewedDesignFixes, _) => Self::DesignFixes,
            (Self::ExportedAssets | Self::ListedAssets, StepSummary::AssetsListed(_)) => Self::ListedAssets,
            (Self::ExportedAssets | Self::ListedAssets, StepSummary::AssetsExported { .. }) => Self::ExportedAssets,
            _ => self,
        }
    }

    /// English rendering of the step title (used by headless callers and unit tests).
    pub fn to_english(&self) -> String {
        match self {
            Self::ReadComments => "Read comments".into(),
            Self::AddedComment => "Added comment".into(),
            Self::RepliedToComment => "Replied to comment".into(),
            Self::ResolvedComment => "Resolved comment".into(),
            Self::ReopenedComment => "Reopened comment".into(),
            Self::DeletedComment => "Deleted comment".into(),
            Self::CheckedFilteredCommands(q) => format!("Checked {q} commands"),
            Self::CheckedAvailableCommands => "Checked available commands".into(),
            Self::InspectedLayerById(id) => format!("Inspected layer #{id}"),
            Self::InspectedLayer => "Inspected layer".into(),
            Self::InspectedDocument => "Inspected document".into(),
            Self::ReadDesignContext => "Read design context".into(),
            Self::ReadDesignDocuments => "Read design documents".into(),
            Self::TookScreenshot => "Took screenshot".into(),
            Self::CreatedLayerNamed { kind, name } => format!("Created {kind} \"{name}\""),
            Self::CreatedLayer { kind } => format!("Created {kind}"),
            Self::UpdatedLayerProperties => "Updated layer properties".into(),
            Self::DeletedLayer => "Deleted layer".into(),
            Self::MovedLayer => "Moved layer".into(),
            Self::BatchCommands(1) => "Batch (1 command)".into(),
            Self::BatchCommands(n) => format!("Batch ({n} commands)"),
            Self::Batch => "Batch commands".into(),
            Self::ListedAvailableFonts => "Listed available fonts".into(),
            Self::ReadStyles => "Read styles".into(),
            Self::ReadVariables => "Read variables".into(),
            Self::SwitchedPage => "Switched page".into(),
            Self::AddedPage => "Added page".into(),
            Self::RanDesignAudit => "Ran design audit".into(),
            Self::AppliedDesignFixes => "Applied design fixes".into(),
            Self::PreviewedDesignFixes => "Previewed design fixes".into(),
            Self::DesignFixes => "Design fixes".into(),
            Self::UpdatedDesignReviewSettings => "Updated design review settings".into(),
            Self::UndidChange => "Undid change".into(),
            Self::RedidChange => "Redid change".into(),
            Self::Undo => "Undo".into(),
            Self::Redo => "Redo".into(),
            Self::CheckingResult => "Checking the result".into(),
            Self::ExportedSelection => "Exported selection".into(),
            Self::ExportedAssets => "Exported assets".into(),
            Self::ListedAssets => "Listed assets".into(),
            Self::LoadedSkillNamed(n) => format!("Loaded skill \"{n}\""),
            Self::LoadedSkill => "Loaded skill".into(),
            Self::DesignSystemSkip => "Design system: keep whether this file goes without one".into(),
            Self::DesignSystemCreate => "Design system: make the 00 · Design System page".into(),
            Self::DesignSystemRead => "Design system: read the 00 · Design System page".into(),
            Self::Raw(s) => s.clone(),
        }
    }
}

/// Structured summary of a tool result, keeping counts and names separate from templates so the UI
/// can translate every variant and compute summaries before clipping oversized raw payloads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StepSummary {
    Empty,
    BatchOutcomes { succeeded: usize, failed: usize },
    Commands(usize),
    DesignFixesPreview(usize),
    DesignFixesApplied(usize),
    DesignFixesTruncated,
    AssetsListed(usize),
    AssetsExported { written: usize, reused: usize },
    Fonts(usize),
    Items(usize),
    Comments(usize),
    Screenshot { width: u64, height: u64 },
    Layer { name: String, dims: Option<(i64, i64)>, children: usize },
    StepsCompleted(usize),
    Styles(usize),
    Variables(usize),
    Score(i64),
    LayerId(u64),
    NothingToUndo,
    NothingToRedo,
    LoadedComments,
    LoadedLayerDetails,
    LoadedFontList,
    Completed,
    Text(String),
}

impl StepSummary {
    /// English rendering of the step summary (used by headless callers and unit tests).
    pub fn to_english(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::BatchOutcomes { succeeded: 0, failed: 0 } => "No commands".into(),
            Self::BatchOutcomes { succeeded, failed: 0 } => plural_nonzero(*succeeded, "command succeeded", "commands succeeded"),
            Self::BatchOutcomes { succeeded: 0, failed } => plural_nonzero(*failed, "command failed", "commands failed"),
            Self::BatchOutcomes { succeeded, failed } => format!("{succeeded} succeeded, {failed} failed"),
            Self::Commands(n) => plural(*n, "command", "commands"),
            Self::DesignFixesPreview(0) => "No fixes to apply".into(),
            Self::DesignFixesPreview(1) => "1 fix previewed".into(),
            Self::DesignFixesPreview(n) => format!("{n} fixes previewed"),
            Self::DesignFixesApplied(0) => "No fixes applied".into(),
            Self::DesignFixesApplied(1) => "1 fix applied".into(),
            Self::DesignFixesApplied(n) => format!("{n} fixes applied"),
            Self::DesignFixesTruncated => "Review incomplete (layer limit reached)".into(),
            Self::AssetsListed(0) => "No assets listed".into(),
            Self::AssetsListed(1) => "1 asset listed".into(),
            Self::AssetsListed(n) => format!("{n} assets listed"),
            Self::AssetsExported { written: 0, reused: 0 } => "No assets exported".into(),
            Self::AssetsExported { written: 1, reused: 0 } => "1 asset exported".into(),
            Self::AssetsExported { written, reused: 0 } => format!("{written} assets exported"),
            Self::AssetsExported { written: 0, reused: 1 } => "1 asset already up to date".into(),
            Self::AssetsExported { written: 0, reused } => format!("{reused} assets already up to date"),
            Self::AssetsExported { written, reused } => format!("{written} exported, {reused} up to date"),
            Self::Fonts(n) => plural(*n, "font", "fonts"),
            Self::Items(n) => plural(*n, "item", "items"),
            Self::Comments(n) => plural(*n, "comment", "comments"),
            Self::Screenshot { width, height } => format!("{width}×{height} screenshot"),
            Self::Layer { name, dims, children } => match (dims, *children) {
                (Some((w, h)), c) if c > 0 => format!("\"{name}\" ({w}×{h}, {})", plural(c, "child", "children")),
                (Some((w, h)), _) => format!("\"{name}\" ({w}×{h})"),
                (None, c) if c > 0 => format!("\"{name}\" ({})", plural(c, "child", "children")),
                _ => format!("\"{name}\""),
            },
            Self::StepsCompleted(0) => "No steps completed".into(),
            Self::StepsCompleted(n) => plural_nonzero(*n, "step completed", "steps completed"),
            Self::Styles(n) => plural(*n, "style", "styles"),
            Self::Variables(n) => plural(*n, "variable", "variables"),
            Self::Score(s) => format!("Score {s}"),
            Self::LayerId(id) => format!("Layer #{id}"),
            Self::NothingToUndo => "Nothing to undo".into(),
            Self::NothingToRedo => "Nothing to redo".into(),
            Self::LoadedComments => "Loaded comments".into(),
            Self::LoadedLayerDetails => "Loaded layer details".into(),
            Self::LoadedFontList => "Loaded font list".into(),
            Self::Completed => "Completed".into(),
            Self::Text(t) => t.clone(),
        }
    }
}

fn canonical_tool_id<'a>(name: &'a str, args: &'a Value) -> &'a str {
    if (name == "run_command" || name == crate::readonly::READ_TOOL)
        && let Some(cmd) = args.get("command").and_then(Value::as_str)
        && !cmd.is_empty()
    {
        cmd
    } else {
        name
    }
}

fn clip_tool_end_details(canonical: &str, text: &str) -> String {
    let trimmed = text.trim();
    let body_max = RAW_DETAILS_MAX_BYTES.saturating_sub(canonical.len().saturating_add(1));
    let limit = if body_max == 0 { RAW_DETAILS_MAX_BYTES } else { body_max };
    clip_raw_details(trimmed, limit)
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

fn split_omission_marker(text: &str) -> Option<(&str, usize, &str)> {
    let mut found = None;
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find(OMIT_PREFIX) {
        let start = search_from + rel;
        let num_start = start + OMIT_PREFIX.len();
        let Some(suffix_rel) = text[num_start..].find(OMIT_SUFFIX) else {
            break;
        };
        let num_str = &text[num_start..num_start + suffix_rel];
        let end = num_start + suffix_rel + OMIT_SUFFIX.len();
        if !num_str.is_empty()
            && num_str.bytes().all(|b| b.is_ascii_digit())
            && let Ok(prev) = num_str.parse::<usize>()
        {
            if found.is_some() {
                return None;
            }
            found = Some((&text[..start], prev, &text[end..]));
            search_from = end;
        } else {
            search_from = num_start;
        }
    }
    found
}

/// Clip `text` so the returned UTF-8 string is strictly at most `max_bytes` bytes including the
/// omission marker, preserving both the beginning and end of the payload. When `text` already
/// contains a single omission marker produced by an earlier clip, its byte count is accumulated so
/// `kept_body_bytes + omitted == original_unclipped_bytes`.
pub fn clip_raw_details(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if let Some((head, prev, tail)) = split_omission_marker(text)
        && let Some(original_len) = head.len().checked_add(prev).and_then(|n| n.checked_add(tail.len()))
        && let Some(budget) = max_bytes.checked_sub(format!("{OMIT_PREFIX}{original_len}{OMIT_SUFFIX}").len())
    {
        let head_budget = (budget / 2).min(head.len());
        let tail_budget = (budget - head_budget).min(tail.len());
        let head_budget = (budget - tail_budget).min(head.len());
        let mut head_end = head_budget;
        while head_end > 0 && !head.is_char_boundary(head_end) {
            head_end -= 1;
        }
        let mut tail_offset = tail.len().saturating_sub(tail_budget);
        while tail_offset < tail.len() && !tail.is_char_boundary(tail_offset) {
            tail_offset += 1;
        }
        let total_omitted = prev.saturating_add(head.len().saturating_sub(head_end)).saturating_add(tail_offset);
        return format!("{}{OMIT_PREFIX}{total_omitted}{OMIT_SUFFIX}{}", &head[..head_end], &tail[tail_offset..]);
    }
    let worst_marker = format!("{OMIT_PREFIX}{}{OMIT_SUFFIX}", text.len());
    let Some(budget) = max_bytes.checked_sub(worst_marker.len()) else {
        return truncate_utf8(text, max_bytes);
    };
    let head_budget = budget / 2;
    let tail_budget = budget - head_budget;
    let mut start = head_budget;
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = text.len().saturating_sub(tail_budget);
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    if start >= end {
        return truncate_utf8(text, max_bytes);
    }
    let omitted = end - start;
    format!("{}{OMIT_PREFIX}{omitted}{OMIT_SUFFIX}{}", &text[..start], &text[end..])
}

/// Format a Details payload (`<header>\n<body>`) strictly within `max_bytes`, clipping `body` to
/// the remaining room so pre-clipped tool outputs preserve their actual omitted-byte count.
pub fn format_raw_details(header: &str, body: &str, max_bytes: usize) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return truncate_utf8(header, max_bytes);
    }
    let body_max = max_bytes.saturating_sub(header.len().saturating_add(1));
    if body_max == 0 {
        return truncate_utf8(header, max_bytes);
    }
    let clipped = clip_raw_details(trimmed, body_max);
    format!("{header}\n{clipped}")
}

/// Structured label for a tool step in the Agent tab, while keeping the canonical command id for
/// expandable details.
pub fn step_title(tool_or_cmd: &str, args: Option<&Value>) -> StepTitle {
    let cmd = match tool_or_cmd {
        "run_command" | "read_command" => args.and_then(|a| a.get("command").and_then(Value::as_str)).unwrap_or(tool_or_cmd),
        other => other,
    };
    if let Some(rest) = cmd.strip_prefix("Skill:") {
        let name = rest.trim();
        return if name.is_empty() { StepTitle::LoadedSkill } else { StepTitle::LoadedSkillNamed(name.to_string()) };
    }
    match cmd {
        "Checking the result" => return StepTitle::CheckingResult,
        "Design system: keep whether this file goes without one" => return StepTitle::DesignSystemSkip,
        "Design system: make the 00 · Design System page" => return StepTitle::DesignSystemCreate,
        "Design system: read the 00 · Design System page" => return StepTitle::DesignSystemRead,
        _ => {}
    }
    if cmd == crate::brief::TOOL_NAME {
        return if args.and_then(|a| a.get("skip")).is_some() {
            StepTitle::DesignSystemSkip
        } else if args.and_then(|a| a.get("spec").or_else(|| a.get("brief"))).is_some() {
            StepTitle::DesignSystemCreate
        } else {
            StepTitle::DesignSystemRead
        };
    }
    let str_arg = |k: &str| args.and_then(|a| a.get(k).and_then(Value::as_str)).filter(|s| !s.trim().is_empty());
    let param_str = |k: &str| {
        str_arg(k).or_else(|| args.and_then(|a| a.get("params").and_then(|p| p.get(k)).and_then(Value::as_str)).filter(|s| !s.trim().is_empty()))
    };
    match cmd {
        "comment.list" => StepTitle::ReadComments,
        "comment.add" => StepTitle::AddedComment,
        "comment.reply" => StepTitle::RepliedToComment,
        "comment.resolve" => {
            let resolved = args.and_then(|a| a.get("resolved").or_else(|| a.pointer("/params/resolved")).and_then(Value::as_bool)).unwrap_or(true);
            if resolved { StepTitle::ResolvedComment } else { StepTitle::ReopenedComment }
        }
        "comment.delete" => StepTitle::DeletedComment,
        "list_commands" => match str_arg("filter").or_else(|| str_arg("prefix")).or_else(|| str_arg("query")) {
            Some(q) => StepTitle::CheckedFilteredCommands(q.to_string()),
            None => StepTitle::CheckedAvailableCommands,
        },
        "get_node" => match args.and_then(|a| a.get("id").and_then(Value::as_u64)) {
            Some(id) => StepTitle::InspectedLayerById(id),
            None => StepTitle::InspectedLayer,
        },
        "inspect_document" => StepTitle::InspectedDocument,
        "design_context" => StepTitle::ReadDesignContext,
        "design_documents" => StepTitle::ReadDesignDocuments,
        "screenshot" => StepTitle::TookScreenshot,
        "create_node" | "node.create" => {
            let kind = param_str("type").unwrap_or("layer").to_string();
            match param_str("name") {
                Some(n) => StepTitle::CreatedLayerNamed { kind, name: n.to_string() },
                None => StepTitle::CreatedLayer { kind },
            }
        }
        "set_properties" | "node.set" => StepTitle::UpdatedLayerProperties,
        "node.delete" => StepTitle::DeletedLayer,
        "node.move" | "object.moveToPage" => StepTitle::MovedLayer,
        "batch" | "command.batch" => {
            let count = args.and_then(|a| a.get("commands").or_else(|| a.pointer("/params/commands")).and_then(Value::as_array)).map(Vec::len);
            match count {
                Some(n) if n > 0 => StepTitle::BatchCommands(n),
                _ => StepTitle::Batch,
            }
        }
        "text.fonts" => StepTitle::ListedAvailableFonts,
        "style.list" => StepTitle::ReadStyles,
        "variable.list" => StepTitle::ReadVariables,
        "page.select" => StepTitle::SwitchedPage,
        "page.add" => StepTitle::AddedPage,
        "design.audit" => StepTitle::RanDesignAudit,
        "design.fix" => {
            let dry_run = args.and_then(|a| a.get("dryRun").or_else(|| a.pointer("/params/dryRun")).and_then(Value::as_bool)).unwrap_or(false);
            if dry_run { StepTitle::PreviewedDesignFixes } else { StepTitle::AppliedDesignFixes }
        }
        "design.configure" => StepTitle::UpdatedDesignReviewSettings,
        "undo" => StepTitle::UndidChange,
        "redo" => StepTitle::RedidChange,
        "export" => StepTitle::ExportedSelection,
        "export_assets" | "file.exportAssets" => {
            let dry_run = args.and_then(|a| a.get("dryRun").or_else(|| a.pointer("/params/dryRun")).and_then(Value::as_bool)).unwrap_or(false);
            let missing_dir = cmd == "file.exportAssets" && args.is_some() && param_str("dir").is_none();
            if dry_run || missing_dir { StepTitle::ListedAssets } else { StepTitle::ExportedAssets }
        }
        c if c == crate::skills::TOOL_NAME || c == "load_skill" => match str_arg("name") {
            Some(n) => StepTitle::LoadedSkillNamed(n.to_string()),
            None => StepTitle::LoadedSkill,
        },
        other => {
            let words: Vec<String> = other.split(['.', '_', '-']).filter(|w| !w.is_empty()).map(|w| w.to_ascii_lowercase()).collect();
            if words.is_empty() {
                StepTitle::Raw(other.to_string())
            } else {
                let mut joined = words.join(" ");
                if let Some(first) = joined.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                StepTitle::Raw(joined)
            }
        }
    }
}

/// Human-readable English label for a tool step in the Agent tab.
pub fn human_step_title(tool_or_cmd: &str, args: Option<&Value>) -> String {
    step_title(tool_or_cmd, args).to_english()
}

/// Count `(succeeded, failed)` when every element of `items` is a batch outcome object carrying a
/// boolean `"ok"` field (as `command.batch` with `onError: "continue"` returns).
fn batch_outcomes(items: &[Value]) -> Option<(usize, usize)> {
    if items.is_empty() {
        return None;
    }
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    for item in items {
        match item.as_object().and_then(|o| o.get("ok")).and_then(Value::as_bool) {
            Some(true) => succeeded += 1,
            Some(false) => failed += 1,
            None => return None,
        }
    }
    Some((succeeded, failed))
}

/// Structured summary of a tool result (parsing structured JSON instead of dumping raw braces/keys).
/// The caller keeps `raw` separately for the expandable Details view.
pub fn step_summary(tool_or_cmd: &str, raw: &str, ok: bool) -> StepSummary {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return StepSummary::Empty;
    }
    if !ok {
        return StepSummary::Text(summarize(trimmed));
    }
    if tool_or_cmd == "list_commands" {
        if trimmed.starts_with("no command matches ") {
            return StepSummary::Commands(0);
        }
        if let Some(first) = trimmed.lines().next()
            && let Some((head, _)) = first.split_once(" (")
        {
            let head = head.trim();
            if let Some(n) = head.strip_suffix(" commands").or_else(|| head.strip_suffix(" command")).and_then(|s| s.parse::<usize>().ok()) {
                return StepSummary::Commands(n);
            }
            return StepSummary::Text(head.to_string());
        }
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if let Some(arr) = v.as_array() {
            if tool_or_cmd == "batch" || tool_or_cmd == "command.batch" {
                if let Some((succeeded, failed)) = batch_outcomes(arr) {
                    return StepSummary::BatchOutcomes { succeeded, failed };
                }
                return StepSummary::BatchOutcomes { succeeded: arr.len(), failed: 0 };
            }
            if arr.iter().all(|item| item.as_object().is_some_and(|o| o.get("step").and_then(Value::as_u64).is_some()))
                && let Some((succeeded, failed)) = batch_outcomes(arr)
            {
                return StepSummary::BatchOutcomes { succeeded, failed };
            }
            if tool_or_cmd == "text.fonts" {
                return StepSummary::Fonts(arr.len());
            }
            return StepSummary::Items(arr.len());
        }
        if let Some(obj) = v.as_object() {
            if let Some(comments) = obj.get("comments").and_then(Value::as_array) {
                return StepSummary::Comments(comments.len());
            }
            if let (Some(w), Some(h)) = (obj.get("width").and_then(Value::as_u64), obj.get("height").and_then(Value::as_u64))
                && (tool_or_cmd == "screenshot" || obj.contains_key("source"))
            {
                return StepSummary::Screenshot { width: w, height: h };
            }
            // `create_node` wraps the created layer under `node` (`{"id": N, "node": {...}}`),
            // while `get_node` returns the layer object directly.
            let node_obj = obj.get("node").and_then(Value::as_object).unwrap_or(obj);
            if let Some(name) = node_obj.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let dims = node_obj
                    .get("absoluteBounds")
                    .and_then(|b| {
                        let w = b.get("width")?.as_f64()?.round();
                        let h = b.get("height")?.as_f64()?.round();
                        (w.is_finite() && h.is_finite()).then_some((w as i64, h as i64))
                    })
                    .or_else(|| {
                        let w = node_obj.get("width")?.as_f64()?.round();
                        let h = node_obj.get("height")?.as_f64()?.round();
                        (w.is_finite() && h.is_finite()).then_some((w as i64, h as i64))
                    });
                // Paged `get_node` responses slice `children` to the requested window while
                // reporting the full count under `truncated.children.total` (and `childCount`).
                let children = node_obj
                    .get("truncated")
                    .and_then(|t| t.pointer("/children/total"))
                    .and_then(Value::as_u64)
                    .filter(|&c| c > 0)
                    .and_then(|c| usize::try_from(c).ok())
                    .or_else(|| {
                        obj.get("truncated")
                            .and_then(|t| t.pointer("/children/total"))
                            .and_then(Value::as_u64)
                            .filter(|&c| c > 0)
                            .and_then(|c| usize::try_from(c).ok())
                    })
                    .or_else(|| node_obj.get("childCount").and_then(Value::as_u64).and_then(|c| usize::try_from(c).ok()))
                    .or_else(|| obj.get("childCount").and_then(Value::as_u64).and_then(|c| usize::try_from(c).ok()))
                    .or_else(|| node_obj.get("children").and_then(Value::as_array).map(Vec::len))
                    .or_else(|| obj.get("children").and_then(Value::as_array).map(Vec::len))
                    .unwrap_or(0);
                return StepSummary::Layer { name: name.to_string(), dims, children };
            }
            if let Some(results) = obj.get("results").and_then(Value::as_array) {
                if let Some((succeeded, failed)) = batch_outcomes(results) {
                    return StepSummary::BatchOutcomes { succeeded, failed };
                }
                return StepSummary::StepsCompleted(results.len());
            }
            if let Some(styles) = obj.get("styles").and_then(Value::as_array) {
                return StepSummary::Styles(styles.len());
            }
            if let Some(vars) = obj.get("variables").and_then(Value::as_array) {
                return StepSummary::Variables(vars.len());
            }
            if obj.get("undone").and_then(Value::as_bool) == Some(false) {
                return StepSummary::NothingToUndo;
            }
            if obj.get("redone").and_then(Value::as_bool) == Some(false) {
                return StepSummary::NothingToRedo;
            }
            if tool_or_cmd == "design.fix" {
                if obj.get("truncated").and_then(Value::as_bool) == Some(true) {
                    return StepSummary::DesignFixesTruncated;
                }
                if let Some(changed) = obj.get("changed").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()) {
                    let dry_run = obj.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
                    return if dry_run { StepSummary::DesignFixesPreview(changed) } else { StepSummary::DesignFixesApplied(changed) };
                }
            }
            if (tool_or_cmd == "export_assets" || tool_or_cmd == "file.exportAssets")
                && let Some(assets) = obj.get("assets").and_then(Value::as_array)
            {
                let written = obj.get("written").and_then(Value::as_u64);
                if written.is_some() || obj.get("dir").and_then(Value::as_str).is_some() {
                    let written = usize::try_from(written.unwrap_or(0)).unwrap_or(usize::MAX);
                    let reused = usize::try_from(obj.get("reused").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(usize::MAX);
                    return StepSummary::AssetsExported { written, reused };
                }
                return StepSummary::AssetsListed(assets.len());
            }
            if let Some(score) = obj.get("score").and_then(Value::as_f64).filter(|s| s.is_finite()) {
                return StepSummary::Score(score.round() as i64);
            }
            if let Some(id) = obj.get("id").and_then(Value::as_u64)
                && is_layer_result(tool_or_cmd, obj)
            {
                return StepSummary::LayerId(id);
            }
            if let Some(msg) = obj.get("message").or_else(|| obj.get("status")).and_then(Value::as_str) {
                return StepSummary::Text(summarize(msg));
            }
            return StepSummary::Completed;
        }
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if trimmed.contains("\"comments\"") {
            return StepSummary::LoadedComments;
        }
        if trimmed.contains("\"absoluteBounds\"") {
            return StepSummary::LoadedLayerDetails;
        }
        if tool_or_cmd == "text.fonts" {
            return StepSummary::LoadedFontList;
        }
        return StepSummary::Completed;
    }
    StepSummary::Text(summarize(trimmed))
}

/// Whether a tool response object's numeric `"id"` field identifies a canvas layer rather than
/// another resource (such as a comment, style, variable, or version).
fn is_layer_result(tool_or_cmd: &str, obj: &serde_json::Map<String, Value>) -> bool {
    matches!(
        tool_or_cmd,
        "create_node"
            | "get_node"
            | "set_properties"
            | "node.create"
            | "node.set"
            | "node.move"
            | "node.delete"
            | "frame.create"
            | "rect.create"
            | "ellipse.create"
            | "text.create"
            | "component.create"
            | "instance.place"
            | "library.place"
            | "object.moveToPage"
    ) || obj.contains_key("node")
        || obj.contains_key("absoluteBounds")
}

/// Short human-readable English summary of a tool result.
pub fn human_step_summary(tool_or_cmd: &str, raw: &str, ok: bool) -> String {
    step_summary(tool_or_cmd, raw, ok).to_english()
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 0 {
        format!("No {many}")
    } else if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn plural_nonzero(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// Why a tool needs the person's Allow, or `None` when it only changes the canvas.
///
/// Canvas edits (layers, styles, variables, components, layout, selection, undo) run at once; a
/// tool that reads or writes a file, joins a server, installs a plugin or downloads a font or an icon library asks.
pub fn approval(tool: &str, args: &Value) -> Option<String> {
    match tool {
        "open_file" => Some("reads a file".into()),
        "save_file" => Some("writes the document to a file".into()),
        "export" => Some("writes an export to a file".into()),
        "export_assets" => Some("writes assets into a project folder".into()),
        "sync_mappings" => Some("reads or writes figcraft.connect.json".into()),
        "compare_design" => Some("reads a capture from disk".into()),
        "component_mappings" => Some("reads a code project".into()),
        "run_command" => {
            let cmd = args.get("command").and_then(Value::as_str).unwrap_or("");
            command_reason(cmd).or_else(|| if cmd == "command.batch" { batch_reason(args.get("params"), 0) } else { None })
        }
        "batch" => batch_reason(Some(args), 0),
        _ => None,
    }
}

/// The first reason a step of a batch needs the person's Allow, nested batches included.
fn batch_reason(params: Option<&Value>, depth: usize) -> Option<String> {
    // Deeper than the engine accepts: refuse to guess, ask.
    if depth > 16 {
        return Some("runs deeply nested commands".into());
    }
    params?.get("commands")?.as_array()?.iter().find_map(|step| {
        let cmd = step.get("command").and_then(Value::as_str).unwrap_or("");
        command_reason(cmd).or_else(|| if cmd == "command.batch" { batch_reason(step.get("params"), depth + 1) } else { None })
    })
}

fn command_reason(cmd: &str) -> Option<String> {
    let file = [
        "file.open",
        "file.save",
        "file.saveAs",
        "file.export",
        "file.import",
        "file.revert",
        "file.recover",
        "file.placeImage",
        "file.exportSvg",
        "file.exportLayers",
        "file.exportFramesPdf",
        "motion.export",
        "file.openRecent",
        "file.reopenClosed",
    ];
    if file.iter().any(|p| cmd.starts_with(p)) {
        return Some("reads or writes a file".into());
    }
    if cmd.starts_with("collab.") {
        return Some("reaches a collaboration server".into());
    }
    if ["plugin.", "plugins.", "library.", "libraries."].iter().any(|p| cmd.starts_with(p)) {
        return Some("installs or runs a plugin, or reaches a library server".into());
    }
    if cmd == "pref.publishServer" {
        return Some("changes where shared files are sent".into());
    }
    if cmd.starts_with("font.download") {
        return Some("downloads a font".into());
    }
    if cmd == "icons.download" {
        return Some("downloads an icon library".into());
    }
    if cmd.starts_with("variable.import") || cmd.starts_with("variable.export") || cmd.starts_with("codeConnect.") {
        return Some("reads or writes a file".into());
    }
    if cmd == "image.place" || cmd == "image.replace" {
        return Some("reads an image file".into());
    }
    // What it repeats may be any of these, and the session alone knows which.
    if cmd == "edit.repeat" {
        return Some("repeats the last command, which may read files".into());
    }
    if cmd == "node.createFromHtml" {
        return Some("may read an HTML file and the images it names".into());
    }
    None
}

/// The instructions an in-app agent gets: the MCP conventions the external clients get, plus how
/// this one is expected to behave in front of the person.
pub fn system_prompt() -> String {
    format!("{}\n\n---\n{}", figcraft_mcp::INSTRUCTIONS, app_rules())
}

/// How the in-app agent behaves in front of the person. A command-line agent gets these alone:
/// FigCraft's tool conventions reach it through the MCP server's own instructions.
pub fn app_rules() -> String {
    "You are the FigCraft agent, running inside the window the user has open. \
They see every change on the canvas as you make it.\n\
- Work in small steps and verify with `screenshot` (or `design_context`) before claiming a screen is done.\n\
- The user's current selection is given with each request; change that unless they name something else.\n\
- Prefer auto layout, components and variables over absolutely placed copies.\n\
- Read and change the file freely: every page and layer is yours to inspect (design_context, inspect_document, get_node, screenshot) \
and to edit (create_node, set_properties, batch, run_command with any command: pages, layers, components, variables, styles, prototype). \
Pages are part of the file's structure, like components: the request lists them with their frames. The design system lives on the page \
'00 · Design System'; screens go on pages named by flow or area (create one with page.add when none fits). A page the user names with @ \
means the frames on it.\n\
- Keep the reply short: say what you changed and which frames it touched. Do not describe the tool calls one by one.\n\
- If a tool is denied or fails, say so plainly and continue with what you can do.\n\
\n\
How you work on a design request (new screens, pages, flows or components; not small edits to existing layers):\n\
1. Foundations first. The file must have the page '00 · Design System'. If the request's page list has none, call `design_system` (no arguments) to check; \
when it says the user chose to go without one, skip this step and design with what the file has. Otherwise propose a design system from what the user said: product and platform, primary colour (and secondary or accent if it helps), greys, light/dark, \
heading and body fonts, corners, shadows, an open-source icon set and its style, tone and copy language. Give it in a few short lines and ask the user \
to confirm or change it, or to say this file needs none; stop there. When the user declines it (or says to stop asking in this file), call \
`design_system` with skip: true so later conversations don't ask again, and go on with the request without one. When the user confirms (or asked you to go ahead without asking), call `design_system` with the spec: it makes \
the page, the variables, the styles and the guidelines. Then lay out the foundations and base components on that page (the `Design system setup` skill). \
When the page exists, read it first (`design_system` with no arguments for its guidelines, design_context for its frames).\n\
2. Design with the system: Theme colours as {$var: name}, Sizes for spacing and corners, the text and shadow styles, existing components; \
icons drawn in the brief's set and style, never emoji. Add a raw value only when nothing fits, and say so.\n\
3. Before you say it is done, load the `Design review` skill and follow it: `design.audit` on what you made, `design.fix` for what it can repair, \
then a screenshot for what no rule measures; fix what is safe to fix."
        .to_string()
}

fn now_id() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canvas_edits_need_no_approval_but_files_do() {
        assert!(approval("create_node", &json!({})).is_none());
        assert!(approval("set_properties", &json!({})).is_none());
        assert!(approval("run_command", &json!({"command": "node.set"})).is_none());
        assert!(approval("run_command", &json!({"command": "file.save"})).is_some());
        assert!(approval("run_command", &json!({"command": "collab.host"})).is_some());
        assert!(approval("save_file", &json!({})).is_some());
        for cmd in ["plugins.runLast", "libraries.publish", "pref.publishServer", "node.createFromHtml", "edit.repeat"] {
            assert!(approval("run_command", &json!({"command": cmd})).is_some(), "{cmd}");
        }
        assert!(approval("screenshot", &json!({})).is_none());
        // Pages and the canvas are the agent's to read and change.
        for cmd in
            ["page.add", "page.select", "page.rename", "page.move", "page.delete", "object.moveToPage", "node.set", "variable.create", "design.fix"]
        {
            assert!(approval("run_command", &json!({"command": cmd})).is_none(), "{cmd}");
        }
        assert!(approval("design_system", &json!({"spec": {}})).is_none());
    }

    #[test]
    fn a_file_command_inside_a_batch_still_asks() {
        let nested = json!({"commands": [{"command": "node.set"}, {"command": "command.batch", "params": {"commands": [{"command": "file.save"}]}}]});
        assert!(approval("batch", &nested).is_some());
        assert!(approval("run_command", &json!({"command": "command.batch", "params": nested})).is_some());
        assert!(approval("batch", &json!({"commands": [{"command": "node.set"}]})).is_none());
    }

    #[test]
    fn old_images_go_even_beside_short_text() {
        let image = crate::neutral::Image { mime: "image/png".into(), data: "A".repeat(5_000) };
        let mut messages: Vec<Message> = (0..30)
            .map(|_| Message {
                role: Role::User,
                blocks: vec![Block::ToolResult {
                    id: "t".into(),
                    name: "screenshot".into(),
                    ok: true,
                    text: "ok".into(),
                    images: vec![image.clone()],
                }],
            })
            .collect();
        trim_messages(&mut messages, 60_000);
        let total: usize = messages.iter().map(message_chars).sum();
        assert!(total <= 60_000, "fits the budget: {total}");
    }

    #[test]
    fn a_text_only_model_gets_no_image_from_earlier_in_the_chat() {
        let messages = vec![Message {
            role: Role::User,
            blocks: vec![Block::Text("look".into()), Block::Image(crate::neutral::Image { mime: "image/png".into(), data: "AAAA".into() })],
        }];
        let sent = without_images(&messages);
        assert!(!sent[0].blocks.iter().any(|b| matches!(b, Block::Image(_))));
        assert!(matches!(messages[0].blocks[1], Block::Image(_)), "the conversation itself keeps it");
    }

    #[test]
    fn trimming_shortens_the_oldest_output_and_keeps_the_last_steps_whole() {
        let mut messages: Vec<Message> = (0..40)
            .map(|_| Message {
                role: Role::User,
                blocks: vec![Block::ToolResult {
                    id: "t".into(),
                    name: "inspect_document".into(),
                    ok: true,
                    text: "x".repeat(5_000),
                    images: vec![],
                }],
            })
            .collect();
        let before: usize = messages.iter().map(message_chars).sum();
        let budget = 60_000;
        assert!(before > budget);
        trim_messages(&mut messages, budget);
        let after: usize = messages.iter().map(message_chars).sum();
        assert!(after <= budget, "fits the budget");
        assert_eq!(messages.len(), 40, "messages stay, their bulk goes");
        match &messages[0].blocks[0] {
            Block::ToolResult { text, .. } => assert_eq!(text, "[older tool output left out]"),
            _ => panic!("a tool result"),
        }
        match &messages[39].blocks[0] {
            Block::ToolResult { text, .. } => assert_eq!(text.len(), 5_000, "the newest step is untouched"),
            _ => panic!("a tool result"),
        }
    }

    #[test]
    fn the_conversation_round_trips_through_its_file() {
        let dir = std::env::temp_dir().join(format!("figcraft-conv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.context.json");
        let mut p = Provider::new("Go", ApiKind::OpenAiCompletions, "https://example.test/v1");
        p.model = "m".into();
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        drop(bridge);
        let mut agent = Agent::new(p.clone(), remote);
        agent.messages.push(Message::user_text("hello"));
        agent.usage.input = 12;
        agent.save_history(&path).expect("saved");
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        drop(bridge);
        let mut back = Agent::new(p, remote);
        back.load_history(&path).expect("loaded");
        assert_eq!(back.messages.len(), 1);
        assert_eq!(back.usage.input, 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn agent_for(base: &str, model: &str) -> Agent {
        let mut p = Provider::new("DeepSeek", ApiKind::OpenAiCompletions, base);
        p.model = model.into();
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        drop(bridge);
        Agent::new(p, remote)
    }

    // The endpoint reporting `limits` for the agent's current connection.
    fn report(agent: &mut Agent, limits: ModelLimits) {
        agent.limits = None;
        agent.look_up_limits_with(std::time::Instant::now(), |_, _| Ok(limits));
    }

    #[test]
    fn the_budget_follows_the_window_the_model_reports() {
        // The stored connection says 128,000 tokens and 8,192 out; the model reports far more.
        let mut agent = agent_for("https://api.deepseek.com/v1", "deepseek-flash");
        let before = agent.budget();
        assert_eq!(before, budget_chars(128_000, 8_192, agent.overhead()), "the connection's window");
        assert!(before > 0);
        report(&mut agent, ModelLimits { context_window: Some(1_048_576), max_output: Some(393_216) });
        assert_eq!(agent.context_window(), 1_048_576);
        assert_eq!(agent.budget(), 800_000, "the model's window reaches the cap");
        assert_eq!(agent.output_limit(), OUTPUT_CAP, "a long answer fits, within the cap");
        let sized = agent.sized_provider();
        assert_eq!(sized.output_limit, Some(OUTPUT_CAP), "the request asks for it");
        assert_eq!(crate::openai::payload(&sized, "s", &[Message::user_text("hi")], &[])["max_tokens"], OUTPUT_CAP);
        // Another model on the same endpoint is not sized by this one's limits.
        agent.provider.model = "deepseek-chat".into();
        assert_eq!(agent.budget(), before);
        assert_eq!(agent.output_limit(), 8_192);
        assert_eq!(agent.sized_provider().output_limit, None, "nothing reported, nothing sent");
    }

    #[test]
    fn the_connections_limits_stand_where_the_model_reports_none_or_less() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        assert_eq!(agent.context_window(), 128_000);
        assert_eq!(agent.output_limit(), 8_192);
        report(&mut agent, ModelLimits { context_window: Some(32_000), max_output: Some(4_096) });
        assert_eq!(agent.output_limit(), 4_096, "never more than the model offers");
        assert_eq!(agent.budget(), (32_000 * CHARS_PER_TOKEN - 24_000).saturating_sub(agent.overhead()));
        agent.provider.max_tokens = 64_000;
        report(&mut agent, ModelLimits { context_window: Some(1_048_576), max_output: Some(100_000) });
        assert_eq!(agent.output_limit(), 64_000, "a higher value set on the connection is kept");
    }

    #[test]
    fn a_failed_lookup_is_tried_again_later_and_for_a_changed_connection() {
        let mut agent = agent_for("https://api.deepseek.com/v1", "deepseek-flash");
        let start = std::time::Instant::now();
        let flash = ModelLimits { context_window: Some(1_048_576), max_output: Some(393_216) };
        agent.look_up_limits_with(start, |_, _| Err("unreachable".into()));
        assert_eq!(agent.context_window(), 128_000, "the connection's values meanwhile");
        let mut asked = false;
        agent.look_up_limits_with(start + std::time::Duration::from_secs(5), |_, _| {
            asked = true;
            Ok(flash)
        });
        assert!(!asked, "not again at once");
        agent.look_up_limits_with(start + LIMITS_RETRY, |_, _| Ok(flash));
        assert_eq!(agent.context_window(), 1_048_576, "the endpoint recovered");
        // A successful lookup stands for that connection.
        agent.look_up_limits_with(start + LIMITS_RETRY * 10, |_, _| {
            asked = true;
            Ok(ModelLimits::default())
        });
        assert!(!asked);

        // A refused key, then a corrected one: the new key is asked at once.
        agent.provider.api_key = "wrong".into();
        agent.look_up_limits_with(start, |_, _| Err("401".into()));
        assert_eq!(agent.context_window(), 128_000);
        agent.provider.api_key = "right".into();
        agent.look_up_limits_with(start, |_, _| Ok(flash));
        assert_eq!(agent.context_window(), 1_048_576);
    }

    #[test]
    fn a_request_never_gets_more_room_than_the_window_leaves() {
        // Through the agent, as a request is sized: the output limit it really asks for, and the
        // instructions and tools every request carries.
        let mut agent = agent_for("https://example.test/v1", "m");
        let overhead = agent.overhead();
        assert!(overhead > 0, "the instructions and tools count");
        for window in [0, 1, 100, 8_000, 16_000, 32_000, 128_000, 1_048_576, u32::MAX] {
            for output in [1, 4_096, 8_192, 32_768, 393_216, u32::MAX] {
                agent.provider.max_tokens = output;
                report(&mut agent, ModelLimits { context_window: Some(window), max_output: Some(output) });
                let budget = agent.budget();
                let answer = (agent.output_limit() as usize) * CHARS_PER_TOKEN;
                let room = (window as usize) * CHARS_PER_TOKEN;
                assert!(budget == 0 || budget + answer + overhead <= room, "{window}/{output}: {budget}");
                assert!(budget <= 800_000);
            }
        }
        assert_eq!(budget_chars(0, 1, 0), 0, "no window, no request");
        assert_eq!(budget_chars(1, 1, 0), 0, "the answer takes all of a one-token window");
        assert_eq!(budget_chars(16_000, 8_000, 0), 24_000);
        assert_eq!(budget_chars(32_000, 8_192, 0), 96_000 - 24_576);
        assert_eq!(budget_chars(32_000, 8_192, 10_000), 96_000 - 24_576 - 10_000);
        assert_eq!(budget_chars(32_000, 8_192, 200_000), 0, "the instructions alone overflow it");
        assert_eq!(budget_chars(u32::MAX, 8_192, 50_000), 800_000);
        assert_eq!(budget_chars(200_000, 32_768, 0), 600_000 - 32_768 * CHARS_PER_TOKEN);
        assert_eq!(budget_chars(128_000, 1_000, 0), 384_000 - 24_000, "at least 24,000 characters stay free");
    }

    #[test]
    fn the_answer_gets_at_most_half_of_a_small_window() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits { context_window: Some(64_000), max_output: Some(64_000) });
        let left = 64_000 - agent.overhead() / CHARS_PER_TOKEN;
        assert!(agent.output_limit() as usize <= left / 2, "half of what the instructions leave");
        assert!(agent.budget() > 0);
    }

    #[test]
    fn a_small_model_with_a_large_output_limit_still_takes_a_panel_sized_request() {
        // 32,000 tokens, half of them offered for the answer: the answer gives way to the request.
        let models = json!({"data": [{"id": "m", "context_window": 32_000, "max_output_tokens": 16_000}]});
        let (base, bodies) = stand_in(models, |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let words = "make the header darker";
        let cancel = Arc::new(AtomicBool::new(false));
        agent.run_turn(words, Some("x".repeat(MIN_REQUEST)), &|_| {}, &cancel).expect("goes out");
        let body: Value = serde_json::from_str(&bodies.try_recv().expect("the request reached the model")).expect("json");
        assert!(body.to_string().contains(words));
        let asked = body["max_tokens"].as_u64().unwrap_or(u64::MAX);
        assert!((1..16_000).contains(&asked), "a smaller answer is asked for: {asked}");
    }

    #[test]
    fn attached_context_goes_entirely_when_not_even_its_start_fits() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        let budget = agent.budget();
        // Words that leave less room than a clipped context's start and note.
        agent.messages.push(Message { role: Role::User, blocks: vec![Block::Context("c".repeat(10_000)), Block::Text("w".repeat(budget - 100))] });
        let sent = agent.sendable().expect("goes out without the context");
        assert_eq!(sent[0].blocks[0], Block::Context(CONTEXT_LEFT_OUT.into()));
        assert_eq!(sent[0].blocks[1], Block::Text("w".repeat(budget - 100)), "the words whole");
    }

    #[test]
    fn a_window_without_room_for_a_request_refuses_it_before_sending() {
        let cancel = Arc::new(AtomicBool::new(false));
        for window in [0, 1, 1_000] {
            let mut agent = agent_for("https://example.test/v1", "m");
            report(&mut agent, ModelLimits { context_window: Some(window), max_output: Some(1) });
            assert_eq!(agent.budget(), 0, "{window}");
            // A request that reached the network would fail on the unreachable test host instead.
            let err = agent.run_turn("hi", None, &|_| {}, &cancel).err().unwrap_or_default();
            assert!(err.contains("leaves no room for a request"), "{window}: {err}");
            assert!(agent.messages.is_empty(), "the refused request is not kept");
        }
    }

    #[test]
    fn a_reopened_conversation_is_sized_by_the_models_limits_not_the_connections() {
        let dir = std::env::temp_dir().join(format!("figcraft-conv-limits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.context.json");
        let step = |_| Message {
            role: Role::User,
            blocks: vec![Block::ToolResult { id: "t".into(), name: "inspect_document".into(), ok: true, text: "x".repeat(10_000), images: vec![] }],
        };
        // 500,000 characters: more than the stored 128,000-token window takes, within the model's.
        let mut agent = agent_for("https://api.deepseek.com/v1", "deepseek-flash");
        agent.messages = (0..50).map(step).collect();
        let total: usize = agent.messages.iter().map(message_chars).sum();
        assert!(total > agent.budget());
        agent.save_history(&path).expect("saved");

        let mut back = agent_for("https://api.deepseek.com/v1", "deepseek-flash");
        back.load_history(&path).expect("loaded");
        assert_eq!(back.messages.iter().map(message_chars).sum::<usize>(), total, "nothing left out on reopening");
        // A failed lookup: the request goes out shortened to the stored window, the conversation
        // keeps all of it.
        let start = std::time::Instant::now();
        back.look_up_limits_with(start, |_, _| Err("unreachable".into()));
        back.trim();
        let sent: usize = back.sendable().expect("fits once shortened").iter().map(message_chars).sum();
        assert!(sent <= back.budget() && sent < total, "sent {sent}");
        assert_eq!(back.messages.iter().map(message_chars).sum::<usize>(), total, "nothing left out while unconfirmed");
        // The lookup succeeds later: the model has room for all of it.
        back.look_up_limits_with(start + LIMITS_RETRY, |_, _| Ok(ModelLimits { context_window: Some(1_048_576), max_output: Some(393_216) }));
        back.trim();
        assert_eq!(back.messages.iter().map(message_chars).sum::<usize>(), total, "the model has room for all of it");
        let sent: usize = back.sendable().expect("fits").iter().map(message_chars).sum();
        assert_eq!(sent, total);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_conversation_whose_last_steps_do_not_fit_is_refused_before_sending() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        let budget = agent.budget();
        // Long messages among the last steps are kept whole by trimming (only tool output there is
        // clipped); each fits alone, together they do not.
        let step = |_| Message::user_text("x".repeat(budget / 4));
        // Older steps trimming would shorten, then recent ones that never fit together.
        agent.messages = (0..10).map(step).collect();
        let before = agent.messages.clone();
        let err = agent.sendable().err().unwrap_or_default();
        assert!(err.contains("too large for the model's context window"), "{err}");
        // Through a request: refused before reaching the (unreachable) endpoint, the new message
        // is not kept, and the older steps keep their output.
        let cancel = Arc::new(AtomicBool::new(false));
        let err = agent.run_turn("hi", None, &|_| {}, &cancel).err().unwrap_or_default();
        assert!(err.contains("even with older tool output left out"), "{err}");
        assert_eq!(serde_json::to_value(&agent.messages).ok(), serde_json::to_value(&before).ok(), "the conversation is unchanged");
    }

    #[test]
    fn images_a_text_only_model_never_gets_cost_the_conversation_no_text() {
        // Begun on a model that reads images: large screenshots beside tool output that fits.
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        let budget = agent.budget();
        let image = crate::neutral::Image { mime: "image/png".into(), data: "AAAA".into() };
        let per_step = budget / (12 * IMAGE_CHARS) + 1;
        agent.messages = (0..12)
            .map(|_| Message {
                role: Role::User,
                blocks: vec![Block::ToolResult {
                    id: "t".into(),
                    name: "screenshot".into(),
                    ok: true,
                    text: "x".repeat(budget / 20),
                    images: vec![image.clone(); per_step],
                }],
            })
            .collect();
        assert!(agent.messages.iter().map(message_chars).sum::<usize>() > budget, "over the budget with the images");
        let before = agent.messages.clone();
        // Switched to a model that reads none.
        agent.provider.vision = false;
        let sent = agent.sendable().expect("fits without the images");
        assert!(
            sent.iter().all(|m| m.blocks.iter().all(|b| match b {
                Block::ToolResult { text, images, .. } => text.starts_with(&"x".repeat(budget / 20)) && images.is_empty(),
                _ => true,
            })),
            "all the text is sent, no image"
        );
        drop(sent);
        agent.trim();
        assert_eq!(serde_json::to_value(&agent.messages).ok(), serde_json::to_value(&before).ok(), "the saved conversation keeps all of it");
    }

    #[test]
    fn stop_during_the_limits_lookup_ends_the_turn_at_once() {
        // An endpoint that takes the connection and never answers.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().take(4).collect();
            std::thread::sleep(std::time::Duration::from_secs(30));
            drop(held);
        });
        let mut agent = agent_for(&format!("http://{addr}/v1"), "m");
        let cancel = Arc::new(AtomicBool::new(false));
        let stopper = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            stopper.store(true, Ordering::Relaxed);
        });
        let started = std::time::Instant::now();
        let stopped = std::sync::Mutex::new(false);
        let result = agent.run_turn(
            "hi",
            None,
            &|e| {
                if let ChatEvent::Done { stopped: true } = e
                    && let Ok(mut s) = stopped.lock()
                {
                    *s = true;
                }
            },
            &cancel,
        );
        assert!(result.is_ok());
        assert!(started.elapsed() < LIMITS_DEADLINE, "Stop does not wait for the endpoint");
        assert!(stopped.lock().map(|s| *s).unwrap_or(false), "the turn ends as stopped");
        assert!(agent.limits.is_none(), "nothing recorded: the next request asks again");
    }

    #[test]
    fn a_request_too_large_on_its_own_leaves_the_conversation_unchanged() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        let budget = agent.budget();
        let step = |_| Message {
            role: Role::User,
            blocks: vec![Block::ToolResult {
                id: "t".into(),
                name: "inspect_document".into(),
                ok: true,
                text: "x".repeat(budget / 10),
                images: vec![],
            }],
        };
        // Older output that a sent request would shorten, with room left for a small request.
        agent.messages = (0..12).map(step).collect();
        let before = agent.messages.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let err = agent.run_turn(&"y".repeat(budget + 1), None, &|_| {}, &cancel).err().unwrap_or_default();
        assert!(err.contains("this request is too large"), "{err}");
        assert_eq!(serde_json::to_value(&agent.messages).ok(), serde_json::to_value(&before).ok(), "the conversation is unchanged");
    }

    #[test]
    fn the_step_limit_defaults_to_sixty_and_takes_a_whole_number() {
        assert_eq!(max_steps_from(None), DEFAULT_MAX_STEPS);
        assert_eq!(DEFAULT_MAX_STEPS, 60);
        assert_eq!(max_steps_from(Some("")), DEFAULT_MAX_STEPS);
        assert_eq!(max_steps_from(Some("  ")), DEFAULT_MAX_STEPS);
        assert_eq!(max_steps_from(Some("200")), 200);
        assert_eq!(max_steps_from(Some(" 1 ")), 1);
        // Nothing that isn't a positive whole number changes it.
        for bad in ["0", "-5", "abc", "12.5", "1e3", "+"] {
            assert_eq!(max_steps_from(Some(bad)), DEFAULT_MAX_STEPS, "{bad}");
        }
        // Large numbers are capped, not ignored.
        assert_eq!(max_steps_from(Some("1000000")), MAX_STEPS_CEILING);
        assert_eq!(max_steps_from(Some("99999999999999999999999")), MAX_STEPS_CEILING);
    }

    /// A stand-in OpenAI-compatible endpoint: `GET /models` gets `models`, and the n-th chat
    /// request gets the streamed chunk `answer(n)`. Returns its address and the chat request
    /// bodies it received.
    fn stand_in(models: Value, answer: impl Fn(usize) -> Value + Send + 'static) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (bodies, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut n = 0;
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut request = String::new();
                let _ = reader.read_line(&mut request);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                let (kind, reply) = if request.starts_with("GET") {
                    ("application/json", models.to_string())
                } else {
                    let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
                    n += 1;
                    ("text/event-stream", format!("data: {}\n\ndata: [DONE]\n\n", answer(n)))
                };
                let _ =
                    write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/v1"), received)
    }

    fn stand_in_agent(base: &str, model: &str) -> Agent {
        let mut agent = agent_for(base, model);
        agent.provider.api_key = "k".into();
        agent
    }

    #[test]
    fn a_turn_stops_at_the_configured_step_limit() {
        // Every answer asks for one more tool call.
        let (base, bodies) = stand_in(json!({"data": []}), |n| {
            json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": format!("c{n}"),
                "function": {"name": crate::skills::TOOL_NAME, "arguments": "{\"name\":\"none\"}"}}]}, "finish_reason": "tool_calls"}]})
        });
        let mut agent = stand_in_agent(&base, "m");
        agent.max_steps = 3;
        let cancel = Arc::new(AtomicBool::new(false));
        let err = agent.run_turn("go", None, &|_| {}, &cancel).expect_err("the limit ends the turn");
        assert!(err.contains("after 3 steps"), "{err}");
        assert!(err.contains(MAX_STEPS_ENV), "the message says how to raise it: {err}");
        assert_eq!(bodies.try_iter().count(), 3, "one request per step, no more");
    }

    #[test]
    fn a_request_too_large_for_the_stored_window_reaches_a_model_that_reports_room_for_it() {
        let models = json!({"data": [{"id": "deepseek-flash", "context_window": 1_048_576, "max_output_tokens": 393_216}]});
        let (base, bodies) = stand_in(models, |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "deepseek-flash");
        let stored = agent.budget();
        let context = "d".repeat(stored + 100_000);
        let cancel = Arc::new(AtomicBool::new(false));
        agent.run_turn("go", Some(context.clone()), &|_| {}, &cancel).expect("sent and answered");
        let body: Value = serde_json::from_str(&bodies.try_recv().expect("the request reached the model")).expect("json");
        assert!(body.to_string().contains(&context), "sent whole");
        assert_eq!(body["max_tokens"], OUTPUT_CAP, "a long answer is asked for");
    }

    #[test]
    fn a_step_of_several_large_tool_results_on_a_small_window_leaves_the_conversation_usable() {
        // A model with a small window, and a step that inspected the document three times.
        let models = json!({"data": [{"id": "m", "context_window": 64_000, "max_output_tokens": 4_096}]});
        let (base, bodies) = stand_in(models, |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let ids = ["c1", "c2", "c3"];
        agent.messages.push(Message::user_text("look at the whole file"));
        agent.messages.push(Message {
            role: Role::Assistant,
            blocks: ids.iter().map(|id| Block::ToolCall { id: (*id).into(), name: "inspect_document".into(), args: json!({}) }).collect(),
        });
        agent.messages.push(Message {
            role: Role::User,
            blocks: ids
                .iter()
                .map(|id| Block::ToolResult {
                    id: (*id).into(),
                    name: "inspect_document".into(),
                    ok: true,
                    text: "x".repeat(TOOL_TEXT_MAX),
                    images: vec![],
                })
                .collect(),
        });
        agent.messages.push(Message { role: Role::Assistant, blocks: vec![Block::Text("Here is the file.".into())] });
        let cancel = Arc::new(AtomicBool::new(false));
        agent.run_turn("now make the header darker", None, &|_| {}, &cancel).expect("the follow-up goes out");
        let body: Value = serde_json::from_str(&bodies.try_recv().expect("the request reached the model")).expect("json");
        let answered: Vec<&str> = body["messages"].as_array().into_iter().flatten().filter_map(|m| m["tool_call_id"].as_str()).collect();
        assert_eq!(answered, ids, "every call keeps its result: {body}");
        assert!(body.to_string().contains("now make the header darker"));
        assert!(agent.messages.iter().map(message_chars).sum::<usize>() < 3 * TOOL_TEXT_MAX, "the saved tool output was clipped");
        // And the request after that.
        agent.run_turn("and the footer", None, &|_| {}, &cancel).expect("still usable");
    }

    #[test]
    fn repeated_requests_with_large_attached_context_stay_usable_and_keep_the_persons_words() {
        let models = json!({"data": [{"id": "m", "context_window": 64_000, "max_output_tokens": 4_096}]});
        let (base, bodies) = stand_in(models, |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let cancel = Arc::new(AtomicBool::new(false));
        // Each request carries the dense design context the panel attaches.
        for step in 0..6 {
            let context = format!("design context {step}: {}", "x".repeat(30_000));
            agent.run_turn(&format!("change step {step}"), Some(context), &|_| {}, &cancel).unwrap_or_else(|e| panic!("step {step}: {e}"));
        }
        let last = bodies.try_iter().last().unwrap_or_default();
        for step in 0..6 {
            assert!(last.contains(&format!("change step {step}")), "the words of step {step} are kept");
        }
        assert!(last.contains(&"x".repeat(30_000)), "the newest context goes whole");
        assert!(last.contains("[older design context left out]") || last.contains("[clipped to fit"), "older context gave way");
    }

    #[test]
    fn a_panel_sized_context_is_clipped_to_fit_a_small_model_and_the_words_go_whole() {
        let models = json!({"data": [{"id": "m", "context_window": 32_000, "max_output_tokens": 4_096}]});
        let (base, bodies) = stand_in(models, |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let words = "make the header darker";
        let context = format!("design context: {}", "x".repeat(MIN_REQUEST));
        let cancel = Arc::new(AtomicBool::new(false));
        agent.run_turn(words, Some(context), &|_| {}, &cancel).expect("goes out with the context clipped");
        assert!(agent.budget() < MIN_REQUEST, "a window smaller than what the panel attaches");
        let body = bodies.try_recv().expect("the request reached the model");
        assert!(body.contains(words) && body.contains("design context: x") && body.contains("[clipped to fit"), "{}", &body[..200.min(body.len())]);
    }

    #[test]
    fn a_large_screenshot_among_the_last_steps_leaves_the_conversation_usable() {
        let mut agent = agent_for("https://example.test/v1", "m");
        report(&mut agent, ModelLimits::default());
        // The self-review's look at the canvas: a detailed PNG far longer than the budget.
        let png = crate::neutral::Image { mime: "image/png".into(), data: "A".repeat(agent.budget() * 2) };
        agent.messages.push(Message::user_text("make a card"));
        agent.messages.push(Message { role: Role::User, blocks: vec![Block::Text(REVIEW_PROMPT.into()), Block::Image(png)] });
        assert!(agent.sendable().is_ok(), "the review step goes out");
        agent.messages.push(Message::user_text("now a darker one"));
        assert!(agent.sendable().is_ok(), "and the requests after it");
    }

    #[test]
    fn a_card_title_names_the_command() {
        assert_eq!(tool_title("run_command", &json!({"command": "frame.create"})), "frame.create");
        assert_eq!(tool_title("screenshot", &json!({})), "screenshot");
    }

    #[test]
    fn human_step_titles_cover_tools_args_and_fallback_ids() {
        assert_eq!(human_step_title("comment.list", None), "Read comments");
        assert_eq!(human_step_title("create_node", Some(&json!({"type": "frame", "name": "Card"}))), "Created frame \"Card\"");
        assert_eq!(
            human_step_title("run_command", Some(&json!({"command": "node.create", "params": {"type": "text", "name": "Title"}}))),
            "Created text \"Title\""
        );
        assert_eq!(human_step_title("batch", Some(&json!({"commands": [{}]}))), "Batch (1 command)");
        assert_eq!(human_step_title("batch", Some(&json!({"commands": [{}, {}]}))), "Batch (2 commands)");
        assert_eq!(human_step_title("batch", None), "Batch commands");
        assert_eq!(human_step_title("get_node", Some(&json!({"id": 42}))), "Inspected layer #42");
        assert_eq!(human_step_title("list_commands", Some(&json!({"filter": "export"}))), "Checked export commands");
        assert_eq!(step_title("Skill: Design review", None), StepTitle::LoadedSkillNamed("Design review".into()));
        assert_eq!(human_step_title("Skill: Design review", None), "Loaded skill \"Design review\"");
        assert_eq!(step_title("Skill:", None), StepTitle::LoadedSkill);
        assert_eq!(step_title("design_system", Some(&json!({"skip": true}))), StepTitle::DesignSystemSkip);
        assert_eq!(step_title("design_system", Some(&json!({"spec": {}}))), StepTitle::DesignSystemCreate);
        assert_eq!(step_title("design_system", Some(&json!({}))), StepTitle::DesignSystemRead);
        assert_eq!(step_title("Design system: make the 00 · Design System page", None), StepTitle::DesignSystemCreate);
        assert_eq!(step_title("Design system: read the 00 · Design System page", None), StepTitle::DesignSystemRead);
        assert_eq!(step_title("Design system: keep whether this file goes without one", None), StepTitle::DesignSystemSkip);
        assert_eq!(human_step_title("frame.create", None), "Frame create");
        assert_eq!(human_step_title("é.step", None), "é step");
    }

    #[test]
    fn human_step_summaries_parse_json_errors_and_truncated_payloads() {
        assert_eq!(human_step_summary("comment.list", "", true), "");
        assert_eq!(human_step_summary("comment.list", r#"{"comments":[{"id":1},{"id":2}]}"#, true), "2 comments");
        assert_eq!(human_step_summary("comment.list", r#"{"comments":[]}"#, true), "No comments");
        assert_eq!(human_step_summary("screenshot", r#"{"width":1440,"height":810,"source":"layers"}"#, true), "1440×810 screenshot");
        assert_eq!(human_step_summary("text.fonts", r#"["Inter","Roboto","SF Pro"]"#, true), "3 fonts");
        assert_eq!(human_step_summary("list_commands", "27 commands (id — label [menu]):\n...", true), "27 commands");
        assert_eq!(
            human_step_summary("get_node", r#"{"name":"Concept D","absoluteBounds":{"width":1440.0,"height":810.0},"children":[{},{}]}"#, true),
            "\"Concept D\" (1440×810, 2 children)"
        );
        // Paged `get_node` returns a single window of children alongside `truncated.children.total`.
        assert_eq!(
            human_step_summary(
                "get_node",
                r#"{"name":"Card","absoluteBounds":{"width":320.0,"height":180.0},"children":[{"id":2}],"truncated":{"children":{"from":1,"shown":1,"total":2,"nextOffset":null}}}"#,
                true
            ),
            "\"Card\" (320×180, 2 children)"
        );
        // `depth: 0` with a positive offset can emit `truncated.children.total: 0` alongside a positive `childCount`.
        assert_eq!(
            human_step_summary(
                "get_node",
                r#"{"name":"Card","absoluteBounds":{"width":320.0,"height":180.0},"childCount":2,"truncated":{"children":{"from":1,"shown":0,"total":0,"nextOffset":null}}}"#,
                true
            ),
            "\"Card\" (320×180, 2 children)"
        );
        assert_eq!(
            human_step_summary("get_node", r#"{"name":"Wide","absoluteBounds":{"width":600.0,"height":400.0},"childCount":64}"#, true),
            "\"Wide\" (600×400, 64 children)"
        );
        // `create_node` returns `{"id": N, "node": {...}}`, not a bare node.
        assert_eq!(
            human_step_summary("create_node", r#"{"id":12,"node":{"id":12,"name":"Card","absoluteBounds":{"width":320.0,"height":180.0}}}"#, true),
            "\"Card\" (320×180)"
        );
        assert_eq!(
            human_step_summary(
                "create_node",
                r#"{"id":12,"node":{"id":12,"name":"Card","absoluteBounds":{"width":320.0,"height":180.0}},"children":[{"id":13},{"id":14}]}"#,
                true
            ),
            "\"Card\" (320×180, 2 children)"
        );
        assert_eq!(human_step_summary("create_node", r#"{"id":12,"node":{"id":12}}"#, true), "Layer #12");
        // Batch outcomes distinguish succeeded vs failed steps (never reporting rolled-back failures as applied).
        assert_eq!(
            human_step_summary(
                "batch",
                r#"[{"step":0,"command":"node.set","ok":false,"error":"no such layer"},{"step":1,"command":"node.set","ok":false,"error":"no such layer"}]"#,
                true
            ),
            "2 commands failed"
        );
        assert_eq!(
            human_step_summary(
                "batch",
                r#"[{"step":0,"command":"node.set","ok":true,"result":{}},{"step":1,"command":"node.set","ok":false,"error":"bad"}]"#,
                true
            ),
            "1 succeeded, 1 failed"
        );
        assert_eq!(
            human_step_summary(
                "command.batch",
                r#"[{"step":0,"command":"node.set","ok":true,"result":{}},{"step":1,"command":"node.set","ok":true,"result":{}}]"#,
                true
            ),
            "2 commands succeeded"
        );
        assert_eq!(human_step_summary("batch", r#"[{"id":1},{"id":2}]"#, true), "2 commands succeeded");
        assert_eq!(human_step_summary("batch", "step 1 (node.set): no such layer", false), "step 1 (node.set): no such layer");
        assert_eq!(human_step_summary("get_node", r#"{"comments": [{"id": 1"#, true), "Loaded comments");
        assert_eq!(human_step_summary("save_file", "permission denied", false), "permission denied");
        // Non-layer numeric IDs (e.g. comment.add) must not be summarized as a canvas Layer #N.
        assert_eq!(step_summary("comment.add", r#"{"id":7,"link":"figcraft://comment/7"}"#, true), StepSummary::Completed);
        assert_eq!(step_summary("create_node", r#"{"id":7}"#, true), StepSummary::LayerId(7));
        // No-op undo/redo must report nothing to undo/redo rather than "Completed".
        assert_eq!(step_summary("undo", r#"{"undone":false}"#, true), StepSummary::NothingToUndo);
        assert_eq!(step_summary("redo", r#"{"redone":false}"#, true), StepSummary::NothingToRedo);
        assert_eq!(step_title("undo", None).for_outcome(&StepSummary::NothingToUndo), StepTitle::Undo);
        assert_eq!(step_title("redo", None).for_outcome(&StepSummary::NothingToRedo), StepTitle::Redo);
    }

    #[test]
    fn list_commands_summaries_use_structured_counts() {
        assert_eq!(step_summary("list_commands", "27 commands (id — label [menu]):\n...", true), StepSummary::Commands(27));
        assert_eq!(step_summary("list_commands", "1 commands (id — label [menu]):\n...", true), StepSummary::Commands(1));
        assert_eq!(human_step_summary("list_commands", "1 commands (id — label [menu]):\n...", true), "1 command");
        assert_eq!(step_summary("list_commands", "no command matches `bogus`", true), StepSummary::Commands(0));
        assert_eq!(human_step_summary("list_commands", "no command matches `bogus`", true), "No commands");
    }

    #[test]
    fn design_fix_distinguishes_previews_and_no_ops() {
        assert_eq!(step_title("design.fix", Some(&json!({"dryRun": true}))), StepTitle::PreviewedDesignFixes);
        assert_eq!(step_title("run_command", Some(&json!({"command": "design.fix", "params": {"dryRun": true}}))), StepTitle::PreviewedDesignFixes);
        assert_eq!(step_title("design.fix", Some(&json!({"dryRun": false}))), StepTitle::AppliedDesignFixes);
        assert_eq!(step_summary("design.fix", r#"{"dryRun":true,"changed":3}"#, true), StepSummary::DesignFixesPreview(3));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":true,"changed":3}"#, true), "3 fixes previewed");
        assert_eq!(step_summary("design.fix", r#"{"dryRun":true,"changed":1}"#, true), StepSummary::DesignFixesPreview(1));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":true,"changed":1}"#, true), "1 fix previewed");
        assert_eq!(step_summary("design.fix", r#"{"dryRun":true,"changed":0}"#, true), StepSummary::DesignFixesPreview(0));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":true,"changed":0}"#, true), "No fixes to apply");
        assert_eq!(step_summary("design.fix", r#"{"dryRun":false,"changed":0}"#, true), StepSummary::DesignFixesApplied(0));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":false,"changed":0}"#, true), "No fixes applied");
        assert_eq!(step_summary("design.fix", r#"{"dryRun":false,"changed":1}"#, true), StepSummary::DesignFixesApplied(1));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":false,"changed":1}"#, true), "1 fix applied");
        assert_eq!(step_summary("design.fix", r#"{"dryRun":false,"changed":4}"#, true), StepSummary::DesignFixesApplied(4));
        assert_eq!(human_step_summary("design.fix", r#"{"dryRun":false,"changed":4}"#, true), "4 fixes applied");
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::DesignFixesPreview(2)), StepTitle::PreviewedDesignFixes);
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::DesignFixesApplied(0)), StepTitle::DesignFixes);
        assert_eq!(StepTitle::PreviewedDesignFixes.for_outcome(&StepSummary::DesignFixesApplied(0)), StepTitle::DesignFixes);
        assert_eq!(StepTitle::PreviewedDesignFixes.for_outcome(&StepSummary::DesignFixesApplied(2)), StepTitle::AppliedDesignFixes);
        assert_eq!(StepTitle::PreviewedDesignFixes.for_outcome(&StepSummary::DesignFixesPreview(0)), StepTitle::PreviewedDesignFixes);
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::Completed), StepTitle::DesignFixes);
        assert_eq!(StepTitle::PreviewedDesignFixes.for_outcome(&StepSummary::Completed), StepTitle::DesignFixes);
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::Empty), StepTitle::DesignFixes);
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::Text("done".into())), StepTitle::DesignFixes);
        assert_eq!(step_summary("design.fix", r#"{"dryRun":true,"truncated":true,"changed":0}"#, true), StepSummary::DesignFixesTruncated);
        assert_eq!(step_summary("design.fix", r#"{"dryRun":false,"truncated":true,"changed":0}"#, true), StepSummary::DesignFixesTruncated);
        assert_eq!(StepSummary::DesignFixesTruncated.to_english(), "Review incomplete (layer limit reached)");
        assert_eq!(StepTitle::AppliedDesignFixes.for_outcome(&StepSummary::DesignFixesTruncated), StepTitle::DesignFixes);
        assert_eq!(StepTitle::PreviewedDesignFixes.for_outcome(&StepSummary::DesignFixesTruncated), StepTitle::DesignFixes);
    }

    #[test]
    fn design_fix_handles_real_truncated_and_cli_shortened_responses() {
        let mut s = figcraft_engine::Session::new();
        let page = s.page().expect("page");
        let _off_grid = s
            .execute(
                "node.create",
                &json!({"type": "frame", "name": "Off grid", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0, "props": {"layout": "vertical", "gap": 13}}),
            )
            .expect("off-grid frame");
        let zero = s.execute("design.fix", &json!({"scope": "page", "limit": 1_000, "rules": ["radius.off-scale"]})).expect("zero-change design.fix");
        let zero_json = serde_json::to_string(&zero).expect("json");
        assert!(zero_json.chars().count() > 160, "expected >160 chars: {zero_json}");
        let shortened = summarize(&zero_json);
        let shortened_summary = step_summary("design.fix", &shortened, true);
        assert_eq!(shortened_summary, StepSummary::Completed);
        assert_eq!(step_title("design.fix", None).for_outcome(&shortened_summary), StepTitle::DesignFixes);

        {
            let doc = s.doc_mut().expect("doc");
            for i in 0..1_002 {
                doc.create(page, figcraft_doc::NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).expect("filler");
            }
        }
        let trunc = s
            .execute("design.fix", &json!({"scope": "page", "limit": 1_000, "rules": ["spacing.off-grid"], "dryRun": true}))
            .expect("truncated dryRun design.fix");
        assert_eq!(trunc["truncated"], true, "{trunc}");
        assert_eq!(trunc["changed"], 0, "{trunc}");
        let trunc_json = serde_json::to_string(&trunc).expect("json");
        let trunc_summary = step_summary("design.fix", &trunc_json, true);
        assert_eq!(trunc_summary, StepSummary::DesignFixesTruncated);
        assert_eq!(step_title("design.fix", Some(&json!({"dryRun": true}))).for_outcome(&trunc_summary), StepTitle::DesignFixes);
    }

    #[test]
    fn reclipping_raw_details_preserves_exact_omitted_byte_count() {
        fn parse_kept_and_omitted(text: &str) -> (usize, usize) {
            let (head, prev, tail) = split_omission_marker(text).expect("single omission marker");
            (head.len() + tail.len(), prev)
        }

        // Pre-clipped 20,000-byte ASCII body re-clipped under a command header keeps exact total.
        let original = "a".repeat(20_000);
        let pre_clipped = clip_raw_details(&original, RAW_DETAILS_MAX_BYTES);
        let formatted = format_raw_details("get_node", &pre_clipped, RAW_DETAILS_MAX_BYTES);
        assert!(formatted.len() <= RAW_DETAILS_MAX_BYTES, "{}", formatted.len());
        let body = formatted.strip_prefix("get_node\n").expect("header");
        let (kept, omitted) = parse_kept_and_omitted(body);
        assert_eq!(kept + omitted, 20_000);

        // Multibyte UTF-8 characters stay on valid boundaries and preserve exact byte totals.
        let multibyte = "é🎉".repeat(3_000);
        let pre_mb = clip_raw_details(&multibyte, RAW_DETAILS_MAX_BYTES);
        let formatted_mb = format_raw_details("get_node", &pre_mb, RAW_DETAILS_MAX_BYTES);
        assert!(formatted_mb.len() <= RAW_DETAILS_MAX_BYTES, "{}", formatted_mb.len());
        let body_mb = formatted_mb.strip_prefix("get_node\n").expect("header");
        let (kept_mb, omitted_mb) = parse_kept_and_omitted(body_mb);
        assert_eq!(kept_mb + omitted_mb, multibyte.len());

        // Ambiguous duplicate markers are treated as literal content instead of corrupting counts.
        let dup_prefix = format!("{OMIT_PREFIX}10{OMIT_SUFFIX}middle{OMIT_PREFIX}20{OMIT_SUFFIX}");
        let dup = format!("{dup_prefix}{}", "z".repeat(10_000));
        assert!(split_omission_marker(&dup).is_none());
        let clipped_dup = clip_raw_details(&dup, RAW_DETAILS_MAX_BYTES);
        assert!(clipped_dup.len() <= RAW_DETAILS_MAX_BYTES);
        assert!(clipped_dup.starts_with(&dup_prefix), "literal markers remain intact");
        let last_start = clipped_dup.rfind(OMIT_PREFIX).expect("new omission marker");
        let num_start = last_start + OMIT_PREFIX.len();
        let suffix_rel = clipped_dup[num_start..].find(OMIT_SUFFIX).expect("new marker suffix");
        let omitted_dup = clipped_dup[num_start..num_start + suffix_rel].parse::<usize>().expect("omitted count");
        let kept_dup = last_start + (clipped_dup.len() - (num_start + suffix_rel + OMIT_SUFFIX.len()));
        assert_eq!(kept_dup + omitted_dup, dup.len());

        // End-to-end `Agent::run_tool` computes Details before `TOOL_TEXT_MAX` clipping.
        for total_len in [20_000usize, 100_000usize] {
            let payload_value = json!({"payload": "x".repeat(total_len - 14)});
            let expected_len = serde_json::to_string(&payload_value).expect("json").len();
            assert_eq!(expected_len, total_len);
            let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
            let reply_value = payload_value.clone();
            let server = std::thread::spawn(move || {
                let call = bridge.calls.recv_timeout(std::time::Duration::from_secs(5)).expect("tool call");
                let _ = call.reply.send(Ok(reply_value));
            });
            let mut agent = agent_for("https://example.test/v1", "m");
            agent.backend = remote;
            let ended = std::sync::Mutex::new(None::<String>);
            let call = Invocation { id: "c1".into(), name: "run_command".into(), args: json!({"command": "long.payload"}), args_raw: String::new() };
            agent.run_tool(
                call,
                &|e| {
                    if let ChatEvent::ToolEnd { text, .. } = e
                        && let Ok(mut out) = ended.lock()
                    {
                        *out = Some(text);
                    }
                },
                &Arc::new(AtomicBool::new(false)),
            );
            server.join().expect("server thread");
            let details = ended.into_inner().expect("ended").expect("ToolEnd received");
            let full = format_raw_details("long.payload", &details, RAW_DETAILS_MAX_BYTES);
            assert!(full.len() <= RAW_DETAILS_MAX_BYTES, "len={}", full.len());
            let body = full.strip_prefix("long.payload\n").expect("header");
            let (kept, omitted) = parse_kept_and_omitted(body);
            assert_eq!(kept + omitted, total_len, "original={total_len}, kept={kept}, omitted={omitted}");
        }
    }

    #[test]
    fn api_key_tool_end_keeps_raw_payload_up_to_8kib_and_summarizes_before_clipping() {
        let mut s = figcraft_engine::Session::new();
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        let server = std::thread::spawn(move || {
            let call = bridge.calls.recv_timeout(std::time::Duration::from_secs(5)).expect("tool call");
            let command = call.params["command"].as_str().unwrap_or_default().to_string();
            let result = if command == "long.output" {
                let children: Vec<Value> = (0..180).map(|i| json!({"id": i + 2, "name": format!("Child {i:03} {}", "x".repeat(48))})).collect();
                Ok(json!({
                    "id": 1,
                    "node": {
                        "id": 1,
                        "name": "Hero Card",
                        "absoluteBounds": {"width": 640.0, "height": 360.0},
                        "children": children,
                    }
                }))
            } else {
                s.execute(&command, &call.params["params"]).map_err(|e| e.to_string())
            };
            let _ = call.reply.send(result);
        });
        let mut agent = agent_for("https://example.test/v1", "m");
        agent.backend = remote;
        let ended = std::sync::Mutex::new(None::<(String, Option<StepSummary>)>);
        let call = Invocation { id: "c1".into(), name: "run_command".into(), args: json!({"command": "long.output"}), args_raw: String::new() };
        agent.run_tool(
            call,
            &|e| {
                if let ChatEvent::ToolEnd { text, summary, .. } = e
                    && let Ok(mut out) = ended.lock()
                {
                    *out = Some((text, summary));
                }
            },
            &Arc::new(AtomicBool::new(false)),
        );
        server.join().expect("server thread");
        let (ended_text, ended_summary) = ended.into_inner().expect("ended").expect("ToolEnd received");
        assert!(ended_text.len() > 4_000, "keeps far more than the 160-char summary: {}", ended_text.len());
        assert!(ended_text.contains("bytes left out"), "clips oversized payloads to 8 KiB");
        assert!(ended_text.len() <= 8_192, "strictly within 8 KiB: {}", ended_text.len());
        assert_eq!(
            ended_summary,
            Some(StepSummary::Layer { name: "Hero Card".into(), dims: Some((640, 360)), children: 180 }),
            "structured summary is parsed from the full JSON before clipping"
        );
    }

    #[test]
    fn self_review_look_includes_actual_screenshot_metadata_in_tool_end() {
        let mut headless = figcraft_mcp::Headless::new();
        figcraft_mcp::Backend::call(
            &mut headless,
            "engine.execute",
            json!({"command": "node.create", "params": {"type": "frame", "name": "Card", "width": 200, "height": 120}}),
        )
        .expect("frame");
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        let server = std::thread::spawn(move || {
            while let Ok(call) = bridge.calls.recv() {
                let answer = figcraft_mcp::Backend::call(&mut headless, &call.method, call.params);
                let _ = call.reply.send(answer);
            }
        });
        let mut agent = agent_for("https://example.test/v1", "m");
        agent.backend = remote;
        let ended = std::sync::Mutex::new(None::<(bool, String, String, Option<StepSummary>)>);
        let img = agent.look(&|e| {
            if let ChatEvent::ToolEnd { ok, title, text, summary, .. } = e
                && let Ok(mut out) = ended.lock()
            {
                *out = Some((ok, title, text, summary));
            }
        });
        drop(agent);
        server.join().expect("server thread");
        assert!(img.is_some(), "self-review captures a screenshot image");
        let (ok, title, text, summary) = ended.into_inner().expect("ended").expect("ToolEnd received");
        assert!(ok);
        assert_eq!(title, "Checking the result");
        assert_ne!(text, "Looking at the canvas", "self-review Details must carry real screenshot metadata, not canned prose");
        assert!(text.contains("\"width\"") && text.contains("\"height\""), "screenshot metadata JSON preserved: {text}");
        assert!(matches!(summary, Some(StepSummary::Screenshot { width, height }) if width > 0 && height > 0), "{summary:?}");
    }

    /// The names of the tools a chat request `body` offers the model.
    fn offered_tools(body: &str) -> Vec<String> {
        let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        v["tools"].as_array().into_iter().flatten().filter_map(|t| t.pointer("/function/name").and_then(Value::as_str).map(str::to_string)).collect()
    }

    #[test]
    fn a_mode_switch_mid_turn_reaches_the_next_request_and_a_developer_mode_turn_stays_read_only() {
        for started_reading in [false, true] {
            let live = Arc::new(AtomicBool::new(started_reading));
            let switch = live.clone();
            // The window switches mode while the first answer's tool call runs.
            let (base, bodies) = stand_in(json!({"data": []}), move |n| {
                if n == 1 {
                    switch.store(!started_reading, Ordering::Relaxed);
                    json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1",
                        "function": {"name": crate::skills::TOOL_NAME, "arguments": "{\"name\":\"none\"}"}}]}, "finish_reason": "tool_calls"}]})
                } else {
                    json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]})
                }
            });
            let mut agent = stand_in_agent(&base, "m");
            agent.read_only = live;
            let cancel = Arc::new(AtomicBool::new(false));
            agent.run_turn("what is this?", None, &|_| {}, &cancel).expect("a turn");
            let bodies: Vec<String> = bodies.try_iter().collect();
            assert_eq!(bodies.len(), 2, "two requests");
            let edits = |body: &str| offered_tools(body).iter().any(|t| mutating(t, &json!({})));
            assert_eq!(edits(&bodies[0]), !started_reading, "the first request has the mode the turn was sent in");
            // Started in Design: the switch reaches the next request. Started in Developer Mode: it holds.
            assert!(!edits(&bodies[1]), "{started_reading}: the next request reads only: {:?}", offered_tools(&bodies[1]));
            assert!(bodies[1].contains("Developer Mode is on"), "{started_reading}: and its instructions say so");
        }
    }

    #[test]
    fn developer_mode_sends_no_tool_that_edits_and_leaving_it_gives_them_back() {
        let (base, bodies) = stand_in(json!({"data": []}), |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let cancel = Arc::new(AtomicBool::new(false));
        agent.read_only.store(true, Ordering::Relaxed);
        agent.run_turn("what is this?", None, &|_| {}, &cancel).expect("a turn");
        let body = bodies.try_recv().expect("the request reached the model");
        let tools = offered_tools(&body);
        assert!(tools.iter().any(|t| t == crate::readonly::READ_TOOL), "{tools:?}");
        for t in &tools {
            // Every tool offered is one Developer Mode runs, and none of them changes the canvas.
            assert_eq!(crate::readonly::refusal(t, &json!({"command": "inspect.code"})), None, "{t} is offered in Developer Mode");
            assert!(!mutating(t, &json!({})), "{t}");
        }
        assert!(body.contains("Developer Mode is on"), "the instructions say so");

        agent.read_only.store(false, Ordering::Relaxed);
        agent.run_turn("make a card", None, &|_| {}, &cancel).expect("a turn");
        let body = bodies.try_recv().expect("the request reached the model");
        let tools = offered_tools(&body);
        for t in ["run_command", "create_node", "set_properties", "batch"] {
            assert!(tools.iter().any(|x| x == t), "{t} is back: {tools:?}");
        }
        assert!(!body.contains("Developer Mode is on"), "and the note is gone");
    }

    #[test]
    fn a_saved_chat_resumes_the_command_line_conversation_in_its_mode() {
        let dir = std::env::temp_dir().join(format!("figcraft-cli-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("chat.context.json");
        for kind in [ApiKind::Codex, ApiKind::ClaudeCode, ApiKind::OpenCode] {
            let cli = kind.cli_kind().expect("a command-line agent");
            let mut agent = agent_for("https://api.example.com/v1", "m");
            agent.set_provider(Provider::new("Agent", kind, ""));
            // Its last turn ran in Developer Mode, in Design, or was interrupted while the mode changed.
            for mode in [Some(true), Some(false), None] {
                agent.cli.set_resume(Some(craft_agent::Resume::new(cli, "s-1", mode)));
                agent.save_history(&path).expect("saved");
                let mut back = agent_for("https://api.example.com/v1", "m");
                back.set_provider(Provider::new("Agent", kind, ""));
                back.load_history(&path).expect("loaded");
                assert_eq!(back.cli.resume(), Some(craft_agent::Resume::new(cli, "s-1", mode)), "{kind:?} {mode:?}");
            }
            let mut back = agent_for("https://api.example.com/v1", "m");
            back.set_provider(Provider::new("Agent", kind, ""));
            back.load_history(&path).expect("loaded");
            // An API connection runs no program: its conversation starts over there.
            back.set_provider(Provider::new("DeepSeek", ApiKind::OpenAiCompletions, "https://api.example.com/v1"));
            assert_eq!(back.cli.resume(), None, "{kind:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_sent_in_developer_mode_reads_only_whatever_the_live_flag_says_when_it_runs() {
        let (base, bodies) = stand_in(json!({"data": []}), |_| json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}));
        let mut agent = stand_in_agent(&base, "m");
        let cancel = Arc::new(AtomicBool::new(false));
        // The flag was set back (another window designs) before the thread took the turn up.
        agent.read_only.store(false, Ordering::Relaxed);
        agent.run_turn_as("what is this?", None, Vec::new(), true, &|_| {}, &cancel).expect("a turn");
        let body = bodies.try_recv().expect("the request reached the model");
        let tools = offered_tools(&body);
        assert!(tools.iter().all(|t| !mutating(t, &json!({}))), "{tools:?}");
        assert!(body.contains("Developer Mode is on"), "the instructions say so");
    }

    #[test]
    fn developer_mode_gives_code_and_changes_offers_assets_and_refuses_edits() {
        use figcraft_engine::Session;
        let mut s = Session::new();
        let made = s.execute("node.create", &json!({"type": "frame", "name": "Card", "width": 200, "height": 120})).expect("a frame");
        let f = made["id"].as_u64().expect("its id");
        s.execute("export.add", &json!({"ids": [f]})).expect("an export setting");
        let version =
            s.execute("file.saveVersion", &json!({"name": "Handoff"})).expect("a version")["id"].as_str().map(str::to_string).expect("its id");
        s.execute("node.set", &json!({"id": f, "props": {"name": "Card large", "width": 240}})).expect("an edit since");
        let code = s.execute("inspect.code", &json!({"id": f, "language": "react"})).expect("code");
        let changes = s.execute("version.compare", &json!({"from": version})).expect("changes");
        let depth = s.undo_depth();

        let calls = [
            json!({"name": crate::readonly::READ_TOOL, "arguments": json!({"command": "inspect.code", "params": {"id": f, "language": "react"}}).to_string()}),
            json!({"name": crate::readonly::READ_TOOL, "arguments": json!({"command": "version.compare", "params": {"from": version}}).to_string()}),
            json!({"name": crate::readonly::OFFER_TOOL, "arguments": json!({"ids": [f]}).to_string()}),
            json!({"name": "create_node", "arguments": json!({"type": "frame"}).to_string()}),
            json!({"name": "run_command", "arguments": json!({"command": "file.exportLayers", "params": {"assets": true, "dir": "."}}).to_string()}),
        ];
        let (base, bodies) = stand_in(json!({"data": []}), move |n| match calls.get(n - 1) {
            Some(call) => {
                json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": format!("c{n}"), "function": call}]}, "finish_reason": "tool_calls"}]})
            }
            None => json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]}),
        });
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        let offered = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = offered.clone();
        let turn = std::thread::spawn(move || {
            let mut p = Provider::new("Stand-in", ApiKind::OpenAiCompletions, &base);
            p.model = "m".into();
            p.api_key = "k".into();
            let mut agent = Agent::new(p, remote);
            agent.read_only.store(true, Ordering::Relaxed);
            let out = move |e: ChatEvent| {
                if let ChatEvent::ExportOffer(a) = e
                    && let Ok(mut o) = seen.lock()
                {
                    o.extend(a.assets);
                }
            };
            agent.run_turn("code, changes and the assets", None, &out, &Arc::new(AtomicBool::new(false)))
        });
        // The window: every call the agent makes runs on the session, as the app runs it.
        let mut commands = Vec::new();
        while !turn.is_finished() {
            let Ok(call) = bridge.calls.recv_timeout(std::time::Duration::from_millis(20)) else { continue };
            let command = call.params["command"].as_str().unwrap_or_default().to_string();
            let answer = s.execute(&command, &call.params["params"]).map_err(|e| e.to_string());
            commands.push(command);
            let _ = call.reply.send(answer);
        }
        turn.join().expect("the turn ends").expect("and succeeds");

        // The tool's answer, as the next request hands it back to the model.
        let bodies: Vec<String> = bodies.try_iter().collect();
        assert_eq!(bodies.len(), 6, "one request per step");
        let result = |i: usize| -> String {
            let v: Value = serde_json::from_str(&bodies[i]).unwrap_or(Value::Null);
            let last = v["messages"].as_array().and_then(|m| m.last()).cloned().unwrap_or(Value::Null);
            assert_eq!(last["role"], "tool", "{last}");
            last["content"].as_str().unwrap_or_default().to_string()
        };
        assert_eq!(serde_json::from_str::<Value>(&result(1)).ok(), Some(code), "the code is inspect.code's");
        assert_eq!(serde_json::from_str::<Value>(&result(2)).ok(), Some(changes), "the changes are the comparison's");
        let assets = offered.lock().map(|o| o.clone()).unwrap_or_default();
        assert_eq!(assets.iter().map(|a| a.id).collect::<Vec<_>>(), vec![f], "the frame is offered for export");
        assert!(result(4).contains("Developer Mode only inspects") && result(5).contains("Developer Mode only inspects"), "edits are refused");
        assert!(commands.iter().all(|c| c.starts_with("inspect.") || c == "version.compare"), "nothing was written: {commands:?}");
        assert_eq!(s.undo_depth(), depth, "and the file is unchanged");
    }

    #[test]
    fn code_longer_than_the_model_is_sent_reaches_the_conversation_whole() {
        use figcraft_engine::Session;
        let mut s = Session::new();
        let f = s.execute("node.create", &json!({"type": "frame", "name": "Long page", "width": 400, "height": 400})).expect("a frame")["id"]
            .as_u64()
            .expect("its id");
        let words = "A paragraph long enough that a few hundred of them make more code than one tool result carries. ".repeat(3);
        for i in 0..300 {
            s.execute("node.create", &json!({"type": "text", "parent": f, "y": i * 20, "text": format!("{i} {words}")})).expect("a text");
        }
        let code = s.execute("inspect.code", &json!({"id": f, "language": "react"})).expect("code")["code"].as_str().expect("text").to_string();
        assert!(code.len() > TOOL_TEXT_MAX, "longer than the model is sent: {}", code.len());

        let call = json!({"name": crate::readonly::READ_TOOL, "arguments": json!({"command": "inspect.code", "params": {"id": f, "language": "react"}}).to_string()});
        let (base, bodies) = stand_in(json!({"data": [{"id": "m", "context_window": 1_000_000, "max_output_tokens": 8_192}]}), move |n| {
            if n == 1 {
                json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": call}]}, "finish_reason": "tool_calls"}]})
            } else {
                json!({"choices": [{"delta": {"content": "Here it is."}, "finish_reason": "stop"}]})
            }
        });
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        let shown = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = shown.clone();
        let turn = std::thread::spawn(move || {
            let mut p = Provider::new("Stand-in", ApiKind::OpenAiCompletions, &base);
            p.model = "m".into();
            p.api_key = "k".into();
            let mut agent = Agent::new(p, remote);
            agent.read_only.store(true, Ordering::Relaxed);
            let out = move |e: ChatEvent| {
                if let ChatEvent::Code { language, code } = e
                    && let Ok(mut o) = seen.lock()
                {
                    o.push((language, code));
                }
            };
            agent.run_turn("the React code of the page", None, &out, &Arc::new(AtomicBool::new(false)))
        });
        while !turn.is_finished() {
            let Ok(call) = bridge.calls.recv_timeout(std::time::Duration::from_millis(20)) else { continue };
            let command = call.params["command"].as_str().unwrap_or_default().to_string();
            let _ = call.reply.send(s.execute(&command, &call.params["params"]).map_err(|e| e.to_string()));
        }
        turn.join().expect("the turn ends").expect("and succeeds");

        let shown = shown.lock().map(|o| o.clone()).unwrap_or_default();
        assert_eq!(shown.len(), 1, "one block of code");
        assert_eq!(shown[0].0, "react");
        assert!(shown[0].1 == code, "the conversation shows inspect.code's text whole");
        let sent: Vec<String> = bodies.try_iter().collect();
        let v: Value = serde_json::from_str(sent.last().map_or("", String::as_str)).unwrap_or(Value::Null);
        let to_model = v["messages"].as_array().and_then(|m| m.iter().rev().find(|x| x["role"] == "tool")).cloned().unwrap_or(Value::Null);
        assert!(to_model["content"].as_str().is_some_and(|t| t.len() < code.len()), "while the model gets a clipped copy");
    }

    #[test]
    fn comment_resolve_distinguishes_resolved_and_reopened() {
        assert_eq!(
            step_title("run_command", Some(&json!({"command": "comment.resolve", "params": {"id": 1, "resolved": false}}))),
            StepTitle::ReopenedComment
        );
        assert_eq!(StepTitle::ReopenedComment.to_english(), "Reopened comment");
        assert_eq!(
            step_title("run_command", Some(&json!({"command": "comment.resolve", "params": {"id": 1, "resolved": true}}))),
            StepTitle::ResolvedComment
        );
        assert_eq!(step_title("comment.resolve", Some(&json!({"id": 1}))), StepTitle::ResolvedComment);
        assert_eq!(step_title("comment.resolve", Some(&json!({"resolved": false}))), StepTitle::ReopenedComment);
    }

    #[test]
    fn export_assets_distinguishes_listings_and_actual_exports() {
        // `dryRun: true` ignores `dir` (matching `crates/mcp/src/tools.rs`).
        assert_eq!(step_title("export_assets", Some(&json!({"dryRun": true, "dir": "/tmp/out"}))), StepTitle::ListedAssets);
        assert_eq!(StepTitle::ListedAssets.to_english(), "Listed assets");
        assert_eq!(step_title("export_assets", Some(&json!({"dir": "/tmp/out"}))), StepTitle::ExportedAssets);
        assert_eq!(step_title("run_command", Some(&json!({"command": "file.exportAssets", "params": {"ids": [1]}}))), StepTitle::ListedAssets);
        assert_eq!(
            step_title("run_command", Some(&json!({"command": "file.exportAssets", "params": {"ids": [1], "dir": "/tmp/out"}}))),
            StepTitle::ExportedAssets
        );

        let listed_0 = step_summary("export_assets", r#"{"assets":[],"skipped":[]}"#, true);
        assert_eq!(listed_0, StepSummary::AssetsListed(0));
        assert_eq!(listed_0.to_english(), "No assets listed");
        let listed_1 = step_summary("file.exportAssets", r#"{"assets":[{"id":1}],"skipped":[]}"#, true);
        assert_eq!(listed_1, StepSummary::AssetsListed(1));
        assert_eq!(listed_1.to_english(), "1 asset listed");
        let listed_3 = step_summary("export_assets", r#"{"assets":[{"id":1},{"id":2},{"id":3}],"skipped":[]}"#, true);
        assert_eq!(listed_3, StepSummary::AssetsListed(3));
        assert_eq!(listed_3.to_english(), "3 assets listed");
        assert_eq!(step_title("export_assets", None).for_outcome(&listed_3), StepTitle::ListedAssets);

        let exp_none = step_summary("export_assets", r#"{"assets":[],"dir":"/out","written":0,"reused":0}"#, true);
        assert_eq!(exp_none.to_english(), "No assets exported");
        let exp_one = step_summary("export_assets", r#"{"assets":[{}],"dir":"/out","written":1,"reused":0}"#, true);
        assert_eq!(exp_one.to_english(), "1 asset exported");
        let exp_many = step_summary("export_assets", r#"{"assets":[{},{}],"dir":"/out","written":2,"reused":0}"#, true);
        assert_eq!(exp_many.to_english(), "2 assets exported");
        let reused_one = step_summary("export_assets", r#"{"assets":[{}],"dir":"/out","written":0,"reused":1}"#, true);
        assert_eq!(reused_one.to_english(), "1 asset already up to date");
        let reused_many = step_summary("export_assets", r#"{"assets":[{},{}],"dir":"/out","written":0,"reused":2}"#, true);
        assert_eq!(reused_many.to_english(), "2 assets already up to date");
        let mixed = step_summary("export_assets", r#"{"assets":[{},{},{}],"dir":"/out","written":2,"reused":1}"#, true);
        assert_eq!(mixed.to_english(), "2 exported, 1 up to date");
        assert_eq!(step_title("export_assets", Some(&json!({"dryRun": true}))).for_outcome(&mixed), StepTitle::ExportedAssets);
    }
}
