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
use crate::{Invocation, Step, Usage};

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
/// Tool output longer than this is clipped before the model sees it.
const TOOL_TEXT_MAX: usize = 60_000;
/// Characters of request the smallest context window takes; a request longer than its model's
/// budget is refused.
pub const MIN_REQUEST: usize = 60_000;
/// The name every command runs as in the app (its avatar, its comment signature).
pub const AGENT_NAME: &str = "FigCraft Agent";
/// What the agent is told when it is handed the canvas to check its own work.
const REVIEW_PROMPT: &str = "Automatic self-review: the canvas after your changes is attached. \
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
    /// A tool call finished (`text` is a short summary for the card).
    ToolEnd { id: String, name: String, ok: bool, title: String, text: String },
    /// The agent wants to do something outside the canvas; `reply` takes the person's answer.
    Permission { id: String, name: String, args: Value, reason: String, reply: Sender<bool> },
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
    session: String,
    usage: Usage,
    /// 0: ask before file and network tools, 1: auto. Shared with the panel's toggle, so changing
    /// it mid-request applies to the next tool call.
    pub permission: Arc<AtomicU8>,
    /// Whether a turn that changed the canvas ends with the agent looking at it once.
    pub review: Arc<AtomicBool>,
    did_edit: bool,
    reviewed: bool,
    /// The panel's event stream, for tool calls a command-line agent makes over MCP (they arrive
    /// on another thread, outside [`run_turn`](Self::run_turn)'s `out`).
    pub sink: Option<Arc<dyn Fn(ChatEvent) + Send + Sync>>,
    /// Where a command-line agent runs (beside the saved chats); a temporary folder without one.
    pub workdir: Option<PathBuf>,
    /// The command-line agent's conversation to resume, and which program it belongs to.
    cli_session: Option<(ApiKind, String)>,
    /// FigCraft's tools served to a command-line agent, started on its first turn.
    endpoint: Option<crate::mcp_http::Endpoint>,
    /// Set by the endpoint when the command-line agent changed the document this turn.
    cli_edited: Arc<AtomicBool>,
    /// The skills `load_skill` answers from.
    pub skills: crate::skills::SkillBook,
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
        let session = format!("figcraft-{}", now_id());
        Self {
            provider,
            messages: Vec::new(),
            http: Http::new(),
            backend,
            system: system_prompt(),
            tools,
            session,
            usage: Usage::default(),
            permission: Arc::new(AtomicU8::new(0)),
            review: Arc::new(AtomicBool::new(true)),
            did_edit: false,
            reviewed: false,
            sink: None,
            workdir: None,
            cli_session: None,
            endpoint: None,
            cli_edited: Arc::new(AtomicBool::new(false)),
            skills: Arc::new(std::sync::RwLock::new(crate::skills::builtins())),
            max_steps: max_steps_from_env(),
        }
    }

    /// Switch the model or the connection. A command-line agent's conversation lives in that
    /// program, so moving to another one starts a new conversation there.
    pub fn set_provider(&mut self, provider: Provider) {
        if self.cli_session.as_ref().is_some_and(|(kind, _)| *kind != provider.kind) {
            self.cli_session = None;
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
        self.cli_session = None;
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
        let mut prompt = String::new();
        if let Some(c) = context.filter(|c| !c.trim().is_empty()) {
            prompt.push_str(&c);
            prompt.push_str("\n\n");
        }
        prompt.push_str(text);
        if self.provider.kind.is_cli() {
            return self.run_cli_turn(&prompt, &images, out, cancel);
        }
        let mut message = Message::user_text(prompt);
        // A model that reads no images is told what was left out rather than failing the request.
        if self.provider.vision {
            message.blocks.extend(images.into_iter().map(Block::Image));
        } else if !images.is_empty() {
            message.blocks.push(Block::Text(format!("[{} attached image(s) left out: this model does not read images]", images.len())));
        }
        self.messages.push(message);
        self.did_edit = false;
        self.reviewed = false;
        self.trim();
        if self.messages.last().map(message_chars).unwrap_or(0) > self.budget() {
            self.messages.pop();
            return Err("this request is too large for the model's context window; attach fewer or smaller images, or shorten it".into());
        }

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

    /// One turn through an installed command-line agent: it runs its own loop and calls
    /// FigCraft's tools over MCP; the tool cards reach the panel from the MCP side.
    fn run_cli_turn(
        &mut self,
        prompt: &str,
        images: &[crate::neutral::Image],
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        self.cli_edited.store(false, Ordering::Relaxed);
        if self.cli_pass(prompt, images, out, cancel)? {
            out(ChatEvent::Done { stopped: true });
            return Ok(());
        }
        // One look at the canvas after a turn that changed it, as the API connections do: the
        // program gets the picture in the same conversation and fixes what it sees.
        if self.review.load(Ordering::Relaxed)
            && self.cli_edited.load(Ordering::Relaxed)
            && !cancel.load(Ordering::Relaxed)
            && let Some(image) = self.look(out)
        {
            // The request itself is done; a model that can't take the picture leaves it at that.
            match self.cli_pass(REVIEW_PROMPT, &[image], out, cancel) {
                Ok(true) => {
                    out(ChatEvent::Done { stopped: true });
                    return Ok(());
                }
                Ok(false) => {}
                Err(e) => out(ChatEvent::Text(format!("(The check of the result did not run: {})", crate::neutral::clip(&e, 200)))),
            }
        }
        out(ChatEvent::Done { stopped: false });
        Ok(())
    }

    /// Run the command-line agent once; `true` when the person stopped it.
    fn cli_pass(
        &mut self,
        prompt: &str,
        images: &[crate::neutral::Image],
        out: &dyn Fn(ChatEvent),
        cancel: &Arc<AtomicBool>,
    ) -> Result<bool, String> {
        let kind = self.provider.kind;
        let program = crate::cli::locate(kind)
            .ok_or_else(|| format!("{} is not installed on this computer; install it or pick another connection", kind.label()))?;
        if self.endpoint.is_none() {
            let sink = self.sink.clone().ok_or_else(|| "the agent has no panel to report to".to_string())?;
            let gate = crate::mcp_http::Gate {
                permission: self.permission.clone(),
                sink,
                cancel: cancel.clone(),
                edited: self.cli_edited.clone(),
                skills: self.skills.clone(),
            };
            let endpoint = crate::mcp_http::start(self.backend.clone(), gate).map_err(|e| format!("can't serve FigCraft's tools: {e}"))?;
            self.endpoint = Some(endpoint);
        }
        let endpoint = self.endpoint.as_ref().ok_or_else(|| "can't serve FigCraft's tools".to_string())?;
        let workdir = self.workdir.clone().unwrap_or_else(|| std::env::temp_dir().join("figcraft-agent"));
        let session = self.cli_session.as_ref().filter(|(k, _)| *k == kind).map(|(_, s)| s.clone());
        let system = app_rules();
        let turn = crate::cli::Turn {
            kind,
            program: &program,
            model: &self.provider.model,
            session: session.as_deref(),
            prompt,
            system: &system,
            mcp_url: &endpoint.url,
            mcp_token: &endpoint.token,
            workdir: &workdir,
            images,
        };
        let mut on_text = |t: &str| out(ChatEvent::Text(t.to_string()));
        let outcome = crate::cli::run(&turn, &mut on_text, cancel);
        if let Some(s) = outcome.session {
            self.cli_session = Some((kind, s));
        }
        self.usage.input = self.usage.input.saturating_add(outcome.usage.input);
        self.usage.output = self.usage.output.saturating_add(outcome.usage.output);
        out(ChatEvent::Usage(self.usage));
        if outcome.stopped {
            return Ok(true);
        }
        match outcome.error {
            Some(e) => Err(e),
            None => Ok(false),
        }
    }

    fn stream(&mut self, out: &dyn Fn(ChatEvent), cancel: &Arc<AtomicBool>) -> Result<Step, String> {
        let mut on_text = |t: &str| {
            out(ChatEvent::Text(t.to_string()));
        };
        // A model that reads no images gets none, also from earlier in the conversation (a chat
        // begun on another connection); the saved conversation keeps them.
        let filtered;
        let messages: &[Message] = if self.provider.vision {
            &self.messages
        } else {
            filtered = without_images(&self.messages);
            &filtered
        };
        let result = match self.provider.kind {
            ApiKind::OpenAiCompletions => {
                crate::openai::stream(&self.http, &self.provider, &self.system, messages, &self.tools, &self.session, &mut on_text, cancel)
            }
            ApiKind::AnthropicMessages => {
                crate::anthropic::stream(&self.http, &self.provider, &self.system, messages, &self.tools, &self.session, &mut on_text, cancel)
            }
            ApiKind::ClaudeCode | ApiKind::Codex | ApiKind::OpenCode => Err("a command-line agent runs its own loop".to_string()),
        };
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
        if call.name == crate::brief::TOOL_NAME {
            let (text, ok) = crate::brief::call(&mut self.backend, &call.args);
            if ok && (call.args.get("spec").is_some() || call.args.get("brief").is_some()) {
                self.did_edit = true;
            }
            out(ChatEvent::ToolEnd {
                id: call.id.clone(),
                name: call.name.clone(),
                ok,
                title: tool_title(&call.name, &call.args),
                text: summarize(&text),
            });
            return Block::ToolResult { id: call.id, name: call.name, ok, text, images: vec![] };
        }
        if call.name == crate::skills::TOOL_NAME {
            let (text, ok) = crate::skills::call(&self.skills, &call.args);
            out(ChatEvent::ToolEnd {
                id: call.id.clone(),
                name: call.name.clone(),
                ok,
                title: tool_title(&call.name, &call.args),
                text: summarize(&text),
            });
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
                    title: call.name.clone(),
                    text: "Denied by the user".into(),
                });
                return result;
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return denied("the user stopped the agent".into());
        }
        let result = figcraft_mcp::call_tool(&mut self.backend, &call.name, &call.args);
        if !result.is_error && mutating(&call.name, &call.args) {
            self.did_edit = true;
        }
        let (text, mut images) = crate::neutral::tool_output(&result);
        // A model that does not read images gets the text alone: sending one would fail the
        // whole request (some endpoints reject it).
        if !self.provider.vision {
            images.clear();
        }
        let text = crate::neutral::clip(&text, TOOL_TEXT_MAX);
        out(ChatEvent::ToolEnd {
            id: call.id.clone(),
            name: call.name.clone(),
            ok: !result.is_error,
            title: tool_title(&call.name, &call.args),
            text: summarize(&text),
        });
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
        out(ChatEvent::ToolEnd {
            id,
            name: "screenshot".into(),
            ok: image.is_some(),
            title: "Checking the result".into(),
            text: if image.is_some() { "Looking at the canvas".into() } else { crate::neutral::clip(&text, 200) },
        });
        image
    }

    /// Save the model's conversation beside the document's chat.
    pub fn save_history(&self, path: &Path) -> Result<(), String> {
        let (cli_kind, cli_session) = match &self.cli_session {
            Some((k, s)) => (Some(*k), Some(s.clone())),
            None => (None, None),
        };
        let file = ContextFile { version: 1, messages: self.messages.clone(), usage: self.usage, cli_kind, cli_session };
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
        self.cli_session = file.cli_kind.zip(file.cli_session);
        self.trim();
        Ok(())
    }

    /// Shorten the oldest tool output when the conversation grows past what the model's context
    /// window takes, so a long session keeps its shape without resending megabytes.
    fn trim(&mut self) {
        let budget = self.budget();
        trim_messages(&mut self.messages, budget);
    }

    /// Characters of conversation the model's context window takes, with room for the answer.
    fn budget(&self) -> usize {
        (self.provider.context_window as usize).saturating_mul(CHARS_PER_TOKEN).saturating_sub(24_000).clamp(MIN_REQUEST, 800_000)
    }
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
/// messages whole: the recent steps are what the model is working from. First old tool output and
/// images go, then long old text; messages stay, so every tool call keeps its result.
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
}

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
            Block::Text(t) => t.len(),
            Block::Image(i) => i.data.len(),
            Block::ToolCall { name, args, .. } => name.len() + args.to_string().len(),
            Block::ToolResult { text, images, .. } => text.len() + images.iter().map(|i| i.data.len()).sum::<usize>(),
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
        return if args.get("spec").is_some() || args.get("brief").is_some() {
            "Design system: make the 00 · Design System page".into()
        } else {
            "Design system: read the 00 · Design System page".into()
        };
    }
    if name == "run_command"
        && let Some(cmd) = args.get("command").and_then(Value::as_str)
    {
        return cmd.to_string();
    }
    name.to_string()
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
1. Foundations first. The file must have the page '00 · Design System'. If the request's page list has none, call `design_system` (no arguments) to check, \
then propose a design system from what the user said: product and platform, primary colour (and secondary or accent if it helps), greys, light/dark, \
heading and body fonts, corners, shadows, an open-source icon set and its style, tone and copy language. Give it in a few short lines and ask the user \
to confirm or change it; stop there. When the user confirms (or asked you to go ahead without asking), call `design_system` with the spec: it makes \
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
        for cmd in ["plugins.runLast", "libraries.publish", "pref.publishServer"] {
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

    /// A stand-in OpenAI-compatible endpoint whose every answer asks for one more tool call;
    /// returns its address and how many requests it has answered.
    fn endless_tool_caller() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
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
                let n = seen.fetch_add(1, Ordering::SeqCst);
                let call = json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": format!("c{n}"),
                    "function": {"name": crate::skills::TOOL_NAME, "arguments": "{\"name\":\"none\"}"}}]}, "finish_reason": "tool_calls"}]});
                let sse = format!("data: {call}\n\ndata: [DONE]\n\n");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{sse}",
                    sse.len()
                );
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/v1"), count)
    }

    #[test]
    fn a_turn_stops_at_the_configured_step_limit() {
        let (base, count) = endless_tool_caller();
        let mut p = Provider::new("Stand-in", ApiKind::OpenAiCompletions, &base);
        p.model = "m".into();
        p.api_key = "k".into();
        let (bridge, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        drop(bridge);
        let mut agent = Agent::new(p, remote);
        agent.max_steps = 3;
        let cancel = Arc::new(AtomicBool::new(false));
        let err = agent.run_turn("go", None, &|_| {}, &cancel).expect_err("the limit ends the turn");
        assert!(err.contains("after 3 steps"), "{err}");
        assert!(err.contains(MAX_STEPS_ENV), "the message says how to raise it: {err}");
        assert_eq!(count.load(Ordering::SeqCst), 3, "one request per step, no more");
    }

    #[test]
    fn a_card_title_names_the_command() {
        assert_eq!(tool_title("run_command", &json!({"command": "frame.create"})), "frame.create");
        assert_eq!(tool_title("screenshot", &json!({})), "screenshot");
    }
}
