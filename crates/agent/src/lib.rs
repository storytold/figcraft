//! FigCraft's in-app agent.
//!
//! Two provider dialects (OpenAI Chat Completions and Anthropic Messages), the tool-call loop on
//! top of [`figcraft_mcp`]'s tool set, and the bridge that lets the loop run on its own thread
//! while the session stays on the UI thread.
//!
//! The app shows a chat panel; the panel owns a [`Worker`], which owns an [`Agent`]. Every tool
//! call goes through [`figcraft_mcp::Backend`], so the in-app agent and an external MCP client
//! behave the same. The command-line agents (Claude Code, Codex, OpenCode) run through craft-agent,
//! with FigCraft's tools and rules from [`tools`].

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod anthropic;
pub mod bridge;
pub mod brief;
pub mod config;
pub mod documents;
pub mod http;
pub mod neutral;
pub mod openai;
pub mod readonly;
pub mod session;
pub mod skills;
pub mod sse;
pub mod tools;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::Value;

pub use config::{AgentsFile, ApiKind, CliPreset, PRESETS, Permission, Preset, Provider, SUBSCRIPTIONS, pick_model};
pub use session::{
    AGENT_NAME, Agent, ChatEvent, RAW_DETAILS_MAX_BYTES, StepSummary, StepTitle, approval, clip_raw_details, format_raw_details, human_step_summary,
    human_step_title, step_summary, step_title, system_prompt,
};

/// Token counts one request used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
}

/// One tool call the model asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Invocation {
    pub id: String,
    pub name: String,
    /// The arguments; `Value::Null` when the model sent text that is not JSON.
    pub args: Value,
    pub args_raw: String,
}

/// One streamed model step: its text, its tool calls and what it used.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub text: String,
    pub calls: Vec<Invocation>,
    pub stop: String,
    pub usage: Usage,
}

/// What the panel tells the worker to do.
pub enum Command {
    Turn {
        text: String,
        context: Option<String>,
        /// Images the person attached (references, a render of the selection).
        images: Vec<neutral::Image>,
        /// The turn reads only (sent in Developer Mode), whatever the live flag says when the
        /// thread takes it up; `None` follows the live flag.
        read_only: Option<bool>,
    },
    /// Switch the model (or endpoint) without losing the conversation.
    SetProvider(Provider),
    /// Move the conversation to another file (the next document's chat): the current one is
    /// saved first, then the new one is read if it exists.
    SetHistory(Option<std::path::PathBuf>),
    Clear,
    Shutdown,
}

/// The agent thread the panel talks to. It lives as long as the conversation does, keeping the
/// messages (and the provider's prompt cache) between turns.
pub struct Worker {
    commands: Sender<Command>,
    /// Events of the running (or last) turn, drained by the panel every frame.
    pub events: Receiver<ChatEvent>,
    /// Set to stop the running turn; the worker clears it when the next one starts.
    pub cancel: Arc<AtomicBool>,
    /// 0: ask before file and network tools, 1: auto.
    pub permission: Arc<AtomicU8>,
    /// Whether a turn that changes the canvas ends with a look at it.
    pub review: Arc<AtomicBool>,
    /// Developer Mode: the next turn gets the read-only tool set ([`readonly`]), and a call to
    /// anything else is refused while it is set.
    pub read_only: Arc<AtomicBool>,
    /// The skills the model can load; the panel keeps it current.
    pub skills: skills::SkillBook,
    /// False once the thread ended (a panic included), so the panel can say so.
    alive: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

/// Clears the worker's `alive` flag however the thread ends, a panic included.
struct Alive(Arc<AtomicBool>);

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl Worker {
    /// Start an agent thread for `provider`, whose tool calls go through `backend`.
    pub fn spawn(provider: Provider, backend: bridge::Remote, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let (commands, inbox) = channel::<Command>();
        let (out, events) = channel::<ChatEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        let permission = Arc::new(AtomicU8::new(0));
        let review = Arc::new(AtomicBool::new(true));
        let read_only = Arc::new(AtomicBool::new(false));
        let skills: skills::SkillBook = Arc::new(std::sync::RwLock::new(skills::builtins()));
        let thread_skills = skills.clone();
        let alive = Arc::new(AtomicBool::new(true));
        let thread_cancel = cancel.clone();
        let thread_permission = permission.clone();
        let thread_review = review.clone();
        let thread_read_only = read_only.clone();
        let thread_alive = alive.clone();
        let handle = std::thread::Builder::new().name("figcraft-agent".into()).spawn(move || {
            let _alive = Alive(thread_alive);
            let mut agent = Agent::new(provider, backend);
            agent.permission = thread_permission;
            agent.review = thread_review;
            agent.read_only = thread_read_only;
            agent.skills = thread_skills;
            let mut history: Option<std::path::PathBuf> = None;
            // Every event wakes the window: it is idle between frames and would otherwise show
            // the answer only on the next mouse move.
            let shared: Arc<dyn Fn(ChatEvent) + Send + Sync> = Arc::new(move |event: ChatEvent| {
                let _ = out.send(event);
                wake();
            });
            agent.sink = Some(shared.clone());
            let sink = |event: ChatEvent| shared(event);
            while let Ok(command) = inbox.recv() {
                match command {
                    Command::Turn { text, context, images, read_only } => {
                        thread_cancel.store(false, Ordering::Relaxed);
                        let read_only = read_only.unwrap_or_else(|| agent.read_only.load(Ordering::Relaxed));
                        match agent.run_turn_as(&text, context, images, read_only, &sink, &thread_cancel) {
                            Ok(()) => {}
                            Err(e) => {
                                sink(ChatEvent::Error(e));
                                sink(ChatEvent::Done { stopped: false });
                            }
                        }
                        if let Some(path) = &history
                            && let Err(e) = agent.save_history(path)
                        {
                            log::warn!("{e}");
                        }
                    }
                    Command::Clear => {
                        agent.clear();
                        if let Some(path) = &history
                            && let Err(e) = agent.save_history(path)
                        {
                            log::warn!("{e}");
                        }
                    }
                    Command::SetProvider(p) => agent.set_provider(p),
                    Command::SetHistory(path) => {
                        if let Some(old) = history.as_ref()
                            && let Err(e) = agent.save_history(old)
                        {
                            log::warn!("{e}");
                        }
                        history = path;
                        // The next conversation starts empty unless its own file holds one: the
                        // last one's messages must not carry over.
                        agent.clear();
                        // A command-line agent runs beside the saved chats, never in a project.
                        if let Some(dir) = history.as_deref().and_then(std::path::Path::parent) {
                            agent.workdir = Some(dir.join("cli"));
                        }
                        let present = history.as_deref().is_some_and(history_present);
                        if present
                            && let Some(new) = history.as_ref()
                            && let Err(e) = agent.load_history(new)
                        {
                            log::warn!("{e}");
                        }
                    }
                    Command::Shutdown => break,
                }
            }
        });
        Self { commands, events, cancel, permission, review, read_only, skills, alive, handle: handle.ok() }
    }

    pub fn send_turn(&self, text: String, context: Option<String>) -> Result<(), String> {
        self.send_turn_with(text, context, Vec::new())
    }

    /// [`send_turn`](Self::send_turn) with images attached to the request.
    pub fn send_turn_with(&self, text: String, context: Option<String>, images: Vec<neutral::Image>) -> Result<(), String> {
        self.commands.send(Command::Turn { text, context, images, read_only: None }).map_err(|_| "the agent thread stopped".to_string())
    }

    /// [`send_turn_with`](Self::send_turn_with) for a turn whose mode was decided when it was
    /// sent: `read_only` (Developer Mode) holds for the whole turn, however the live flag changes
    /// before the thread takes it up.
    pub fn send_turn_as(&self, text: String, context: Option<String>, images: Vec<neutral::Image>, read_only: bool) -> Result<(), String> {
        self.commands.send(Command::Turn { text, context, images, read_only: Some(read_only) }).map_err(|_| "the agent thread stopped".to_string())
    }

    pub fn clear(&self) -> Result<(), String> {
        self.commands.send(Command::Clear).map_err(|_| "the agent thread stopped".to_string())
    }

    pub fn set_provider(&self, provider: Provider) -> Result<(), String> {
        self.commands.send(Command::SetProvider(provider)).map_err(|_| "the agent thread stopped".to_string())
    }

    /// Ask the running turn to stop; the layer edits it already made stay.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn set_auto(&self, auto: bool) {
        self.permission.store(u8::from(auto), Ordering::Relaxed);
    }

    pub fn set_review(&self, on: bool) {
        self.review.store(on, Ordering::Relaxed);
    }

    /// Developer Mode on or off: the next turn reads only, or gets the full tool set back.
    pub fn set_read_only(&self, on: bool) {
        self.read_only.store(on, Ordering::Relaxed);
    }

    /// False once the agent thread ended (a panic included).
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Move the conversation to another file (the next document's chat).
    pub fn set_history(&self, path: Option<std::path::PathBuf>) -> Result<(), String> {
        self.commands.send(Command::SetHistory(path)).map_err(|_| "the agent thread stopped".to_string())
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        // The thread may be waiting on the network; it ends after that answer. Dropping the
        // handle detaches it rather than blocking the UI thread here.
        self.handle.take();
    }
}

/// Whether a connection of this kind can be sent a request with no tools at all ([`complete`]):
/// only the HTTP endpoints, which are sent no tool definitions. A command-line agent can't be
/// vouched for: each merges the person's own configuration into what FigCraft hands it (OpenCode's
/// agents and MCP servers, Claude Code's hooks, Codex's shell and MCP servers), so what it may run
/// is not FigCraft's to decide.
pub fn answers_without_tools(kind: ApiKind) -> bool {
    !kind.is_cli()
}

/// What [`complete`] answers when the model stopped at its answer length: the endpoint's own
/// limit where none was asked for (an endpoint that reports no output limit isn't sent one).
pub const CUT_SHORT: &str = "the model's answer was cut off at its length limit";

/// One request on its own, outside any conversation and with no tools: the model's whole answer to
/// `prompt`. A connection that can't be held to no tools ([`answers_without_tools`]) is refused
/// before anything is sent; an answer the model stopped at its length limit is [`CUT_SHORT`], so
/// the caller can ask for less at once. Setting `cancel` stops it.
pub fn complete(provider: &Provider, system: &str, prompt: &str, cancel: &Arc<AtomicBool>) -> Result<String, String> {
    match complete_partial(provider, system, prompt, cancel)? {
        (_, true) => Err(CUT_SHORT.to_string()),
        (text, false) => Ok(text),
    }
}

/// [`complete`], keeping an answer the model stopped at its length limit: the text it gave, and
/// whether it was cut off there, for a caller that can say what is wrong with the part it got.
pub fn complete_partial(provider: &Provider, system: &str, prompt: &str, cancel: &Arc<AtomicBool>) -> Result<(String, bool), String> {
    if !answers_without_tools(provider.kind) {
        return Err(format!(
            "{} runs with the tools of its own setup, so it isn't sent this request; connect a model with an API key in the Agent tab",
            provider.kind.label()
        ));
    }
    let http = http::Http::new();
    let messages = [neutral::Message::user_text(prompt)];
    let mut text = String::new();
    let mut on_text = |t: &str| text.push_str(t);
    let step = if provider.kind == ApiKind::OpenAiCompletions {
        openai::stream(&http, provider, system, &messages, &[], "figcraft-one-request", &mut on_text, cancel)?
    } else {
        anthropic::stream(&http, provider, system, &messages, &[], "figcraft-one-request", &mut on_text, cancel)?
    };
    // OpenAI-compatible endpoints say "length", the Messages API "max_tokens".
    let cut = matches!(step.stop.as_str(), "length" | "max_tokens");
    Ok((if step.text.is_empty() { text } else { step.text }, cut))
}

/// `provider` sized for requests on their own ([`complete`]) with the instructions `system`, as
/// the Agent tab sizes its own: the context window and output limit its endpoint reports for the
/// model, else the connection's, the output limit kept to half of what the window leaves. The
/// endpoint is asked once, within the Agent's deadline; one that doesn't answer leaves the
/// connection's limits in use.
pub fn sized_for_requests(provider: &Provider, system: &str) -> Provider {
    let reported = if answers_without_tools(provider.kind) {
        model_limits(&http::Http::with_deadline(session::LIMITS_DEADLINE), provider).unwrap_or_default()
    } else {
        ModelLimits::default()
    };
    session::sized(provider, reported, system.len())
}

/// A provider's `/models` catalog: model ids plus any per-model thinking effort capabilities
/// advertised by the endpoint.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelCatalog {
    pub models: Vec<String>,
    pub efforts: BTreeMap<String, Vec<config::Reasoning>>,
}

/// The model ids and advertised thinking effort capabilities an endpoint lists (`GET {base}/models`).
pub fn list_model_catalog(provider: &Provider) -> Result<ModelCatalog, String> {
    if let Some(kind) = provider.kind.cli_kind() {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(listed) = craft_agent::cli::models(kind) {
            return Ok(ModelCatalog { models: listed, efforts: BTreeMap::new() });
        }
        let _ = kind;
        return Err(format!("{} keeps its own model list", provider.kind.label()));
    }
    let v = fetch_models(&http::Http::new(), provider)?;
    catalog_in(&v, provider.kind)
}

/// The model ids an endpoint lists (`GET {base}/models`).
pub fn list_models(provider: &Provider) -> Result<Vec<String>, String> {
    list_model_catalog(provider).map(|c| c.models)
}

fn catalog_in(list: &Value, kind: ApiKind) -> Result<ModelCatalog, String> {
    let mut ids = Vec::new();
    let mut efforts = BTreeMap::new();
    if let Some(entries) = list.get("data").and_then(Value::as_array) {
        for entry in entries {
            let Some(id) = entry.get("id").and_then(Value::as_str) else { continue };
            ids.push(id.to_string());
            if kind == ApiKind::OpenAiCompletions
                && !id.trim().is_empty()
                && let Some(choices) = efforts_from_model(entry)
            {
                efforts.insert(id.trim().to_string(), choices);
            }
        }
    }
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err("the endpoint listed no models; type the model id instead".into());
    }
    Ok(ModelCatalog { models: ids, efforts })
}

fn map_efforts(arr: &[Value], allow_off: bool) -> Vec<config::Reasoning> {
    use config::Reasoning;
    let has = |name: &str| arr.iter().any(|v| v.as_str() == Some(name));
    let mut choices = Vec::new();
    if allow_off && has("none") {
        choices.push(Reasoning::Off);
    }
    for (name, level) in [("low", Reasoning::Low), ("medium", Reasoning::Medium), ("high", Reasoning::High)] {
        if has(name) {
            choices.push(level);
        }
    }
    if choices.is_empty() {
        return Vec::new();
    }
    choices.insert(0, Reasoning::Auto);
    choices
}

fn openrouter_efforts(entry: &Value) -> Option<Vec<config::Reasoning>> {
    use config::Reasoning;
    let supported_params = entry.get("supported_parameters").and_then(Value::as_array);
    let reasoning_obj = entry.get("reasoning").and_then(Value::as_object);
    if supported_params.is_none() && reasoning_obj.is_none() {
        return None;
    }
    if let Some(params) = supported_params
        && !params.iter().any(|p| p.as_str() == Some("reasoning_effort"))
    {
        return Some(Vec::new());
    }
    let Some(reasoning) = reasoning_obj else {
        return Some(Vec::new());
    };
    let mandatory = reasoning.get("mandatory").and_then(Value::as_bool).unwrap_or(false);
    match reasoning.get("supported_efforts") {
        None => Some(Vec::new()),
        Some(Value::Null) => Some(if mandatory { Reasoning::CHOICES_NO_OFF } else { Reasoning::CHOICES }.to_vec()),
        Some(Value::Array(arr)) => Some(map_efforts(arr, !mandatory)),
        Some(_) => Some(Vec::new()),
    }
}

fn deepseek_efforts(entry: &Value) -> Option<Vec<config::Reasoning>> {
    use config::Reasoning;
    let effort = entry.get("effort").and_then(Value::as_object)?;
    let Some(levels) = effort.get("supported_levels").and_then(Value::as_array) else {
        return Some(Vec::new());
    };
    let id = entry.get("id").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
    let bare = id.rsplit('/').next().unwrap_or(&id);
    let base = bare.split(':').next().unwrap_or(bare);
    let has_prefix = |p: &str| base.strip_prefix(p).is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.', '_']));
    // Mandatory-thinking models cannot disable thinking for tool calls.
    if has_prefix("deepseek-reasoner") || has_prefix("deepseek-r1") {
        return Some(Vec::new());
    }
    if !levels.iter().any(|v| matches!(v.as_str(), Some("none" | "low" | "medium" | "high" | "max"))) {
        return Some(Vec::new());
    }
    // DeepSeek requires returning streamed `reasoning_content` on subsequent assistant tool-call
    // messages while thinking mode is active (400 if omitted). FigCraft's OpenAI Chat Completions
    // adapter currently discards `reasoning_content`, so only `None` (`"none"`, thinking disabled)
    // works across multi-turn agent tool calls.
    Some(Reasoning::CHOICES_OFF_ONLY.to_vec())
}

fn opencode_efforts(entry: &Value) -> Option<Vec<config::Reasoning>> {
    let reasoning = entry.get("capabilities").and_then(Value::as_object)?.get("reasoning").and_then(Value::as_object)?;
    if reasoning.get("supported").and_then(Value::as_bool) == Some(false) {
        return Some(Vec::new());
    }
    let Some(efforts) = reasoning.get("effort").and_then(Value::as_array) else {
        return Some(Vec::new());
    };
    Some(map_efforts(efforts, true))
}

fn efforts_from_model(entry: &Value) -> Option<Vec<config::Reasoning>> {
    openrouter_efforts(entry).or_else(|| deepseek_efforts(entry)).or_else(|| opencode_efforts(entry))
}

/// The limits an endpoint reports for one model, in tokens; `None` where it reports none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelLimits {
    pub context_window: Option<u32>,
    pub max_output: Option<u32>,
}

/// The selected model's limits from the endpoint's `/models` metadata, where it lists them.
pub fn model_limits(http: &http::Http, provider: &Provider) -> Result<ModelLimits, String> {
    if provider.kind.is_cli() || provider.model.trim().is_empty() {
        return Ok(ModelLimits::default());
    }
    Ok(limits_in(&fetch_models(http, provider)?, provider.model.trim()))
}

/// Reads `model`'s limits out of a `/models` answer. Endpoints name them differently: DeepSeek
/// `context_window` / `max_output_tokens`, OpenRouter `context_length` and
/// `top_provider.max_completion_tokens`, Anthropic `max_input_tokens` / `max_tokens`, LM Studio
/// `max_context_length`.
fn limits_in(list: &Value, model: &str) -> ModelLimits {
    let Some(entry) = list.get("data").and_then(Value::as_array).and_then(|a| a.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(model)))
    else {
        return ModelLimits::default();
    };
    let first = |paths: &[&[&str]]| {
        paths.iter().find_map(|path| {
            let v = path.iter().try_fold(entry, |v, key| v.get(*key))?;
            v.as_u64().filter(|n| *n > 0).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        })
    };
    ModelLimits {
        context_window: first(&[&["context_window"], &["context_length"], &["max_input_tokens"], &["max_context_length"]]),
        max_output: first(&[&["max_output_tokens"], &["max_completion_tokens"], &["top_provider", "max_completion_tokens"], &["max_tokens"]]),
    }
}

/// `GET {base}/models`, with the key the endpoint's dialect expects.
fn fetch_models(http: &http::Http, provider: &Provider) -> Result<Value, String> {
    let url = format!("{}/models", provider.base_url.trim_end_matches('/'));
    let mut headers: Vec<(&str, String)> = match provider.kind {
        ApiKind::AnthropicMessages => vec![("x-api-key", provider.api_key.trim().to_string()), ("anthropic-version", "2023-06-01".to_string())],
        _ => vec![("authorization", format!("Bearer {}", provider.api_key.trim()))],
    };
    if provider.api_key.trim().is_empty() {
        headers.retain(|(k, _)| *k == "anthropic-version");
    }
    http.get_json(&url, &headers)
}

/// Whether a saved conversation exists at `path`. A missing file is the normal first-chat case
/// and stays silent; any other failure to look is logged by kind only, as the path is private.
fn history_present(path: &std::path::Path) -> bool {
    match std::fs::metadata(path) {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            log::warn!("can't check the saved conversation: {}", e.kind());
            false
        }
    }
}

#[cfg(test)]
mod complete_tests {
    use super::{ApiKind, Provider, complete};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_command_line_agent_is_never_started_for_a_request_without_tools() {
        // Each merges the person's own setup (MCP servers, agents, hooks, a shell) into its run:
        // refused before the program is looked for, so it can't run even where it is installed.
        for kind in [ApiKind::ClaudeCode, ApiKind::Codex, ApiKind::OpenCode] {
            let provider = Provider::new("Agent", kind, "");
            let err = complete(&provider, "rules", "name these", &Arc::new(AtomicBool::new(false))).unwrap_err();
            assert!(err.contains("tools of its own setup"), "{kind:?}: {err}");
        }
    }
}

#[cfg(test)]
mod history_present_tests {
    use super::history_present;

    #[test]
    fn missing_and_unreachable_paths_are_absent_and_existing_is_present() {
        let dir = std::env::temp_dir().join(format!("figcraft-agent-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file.txt");
        std::fs::write(&file, b"x").unwrap();

        assert!(history_present(&file));
        assert!(!history_present(&dir.join("missing.json")));
        // A parent that is a regular file fails with a non-NotFound error (the warn arm).
        assert!(!history_present(&file.join("child")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod model_limits_tests {
    use super::{ModelLimits, limits_in};
    use serde_json::json;

    #[test]
    fn the_selected_models_window_and_output_limit_are_read() {
        let list = json!({"data": [
            {"id": "deepseek-chat", "context_window": 131072, "max_output_tokens": 8192},
            {"id": "deepseek-flash", "context_window": 1048576, "max_output_tokens": 393216},
        ]});
        assert_eq!(limits_in(&list, "deepseek-flash"), ModelLimits { context_window: Some(1_048_576), max_output: Some(393_216) });
    }

    #[test]
    fn other_endpoints_names_for_the_limits_are_read() {
        let openrouter = json!({"data": [{"id": "a/b", "context_length": 200000, "top_provider": {"max_completion_tokens": 64000}}]});
        assert_eq!(limits_in(&openrouter, "a/b"), ModelLimits { context_window: Some(200_000), max_output: Some(64_000) });
        let anthropic = json!({"data": [{"id": "claude", "max_input_tokens": 200000, "max_tokens": 32000}]});
        assert_eq!(limits_in(&anthropic, "claude"), ModelLimits { context_window: Some(200_000), max_output: Some(32_000) });
    }

    #[test]
    fn a_list_without_the_model_or_its_limits_reports_none() {
        let list = json!({"data": [{"id": "plain"}, {"id": "zero", "context_window": 0, "max_output_tokens": "lots"}]});
        assert_eq!(limits_in(&list, "plain"), ModelLimits::default());
        assert_eq!(limits_in(&list, "zero"), ModelLimits::default());
        assert_eq!(limits_in(&list, "missing"), ModelLimits::default());
        assert_eq!(limits_in(&json!({"error": "no"}), "plain"), ModelLimits::default());
    }
}

#[cfg(test)]
mod model_catalog_tests {
    use super::{ApiKind, catalog_in, config::Reasoning};
    use serde_json::json;

    #[test]
    fn catalog_in_reads_advertised_reasoning_efforts_for_openai_compatible_providers() {
        let list = json!({"data": [
            {
                "id": "anthropic/claude-sonnet-5.6",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": true, "supported_efforts": ["max", "xhigh", "high", "medium", "low"]}
            },
            {
                "id": "anthropic/claude-sonnet-4.6",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": false, "supported_efforts": ["max", "high", "medium", "low", "none"]}
            },
            {
                "id": "anthropic/claude-sonnet-4.5",
                "supported_parameters": ["temperature", "tools"]
            },
            {
                "id": "qwen/qwen3-coder",
                "supported_parameters": ["tools"]
            },
            {
                "id": "qwen/qwen3.8-27b",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": false, "supported_efforts": ["xhigh", "medium", "low", "none"]}
            },
            {
                "id": "deepseek/deepseek-v4.1-flash",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": false, "supported_efforts": ["max", "high", "low", "none"]}
            },
            {
                "id": "openrouter/auto",
                "supported_parameters": ["reasoning_effort"]
            },
            {
                "id": "null-optional",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": false, "supported_efforts": null}
            },
            {
                "id": "null-mandatory",
                "supported_parameters": ["reasoning_effort"],
                "reasoning": {"mandatory": true, "supported_efforts": null}
            },
            {
                "id": "gpt-4.1"
            }
        ]});

        let catalog = catalog_in(&list, ApiKind::OpenAiCompletions);
        assert!(catalog.is_ok(), "expected valid catalog: {catalog:?}");
        let Ok(catalog) = catalog else { return };
        assert_eq!(
            catalog.efforts.get("anthropic/claude-sonnet-5.6").map(Vec::as_slice),
            Some(&[Reasoning::Auto, Reasoning::Low, Reasoning::Medium, Reasoning::High][..])
        );
        assert_eq!(catalog.efforts.get("anthropic/claude-sonnet-4.6").map(Vec::as_slice), Some(Reasoning::CHOICES));
        assert_eq!(catalog.efforts.get("anthropic/claude-sonnet-4.5").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(catalog.efforts.get("qwen/qwen3-coder").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(
            catalog.efforts.get("qwen/qwen3.8-27b").map(Vec::as_slice),
            Some(&[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::Medium][..])
        );
        assert_eq!(
            catalog.efforts.get("deepseek/deepseek-v4.1-flash").map(Vec::as_slice),
            Some(&[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High][..])
        );
        assert_eq!(catalog.efforts.get("openrouter/auto").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(catalog.efforts.get("null-optional").map(Vec::as_slice), Some(Reasoning::CHOICES));
        assert_eq!(catalog.efforts.get("null-mandatory").map(Vec::as_slice), Some(Reasoning::CHOICES_NO_OFF));
        assert!(!catalog.efforts.contains_key("gpt-4.1"), "entries without metadata must fall back to static heuristics");

        let anthropic_catalog = catalog_in(&list, ApiKind::AnthropicMessages);
        assert!(anthropic_catalog.is_ok(), "expected valid anthropic catalog: {anthropic_catalog:?}");
        let Ok(anthropic_catalog) = anthropic_catalog else { return };
        assert!(anthropic_catalog.efforts.is_empty());
    }

    #[test]
    fn catalog_in_restricts_deepseek_efforts_to_tool_safe_none() {
        let list = json!({"data": [
            {"id": "deepseek-flash", "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"}},
            {"id": "deepseek-v4-pro", "effort": {"supported_levels": ["low", "high", "max"], "default_level": "high"}},
            {"id": "deepseek-high-only", "effort": {"supported_levels": ["high", "max"]}},
            {"id": "deepseek-reasoner", "effort": {"supported_levels": ["low", "high"]}},
            {"id": "deepseek-none", "effort": {"supported_levels": []}},
        ]});
        let catalog = catalog_in(&list, ApiKind::OpenAiCompletions);
        assert!(catalog.is_ok(), "expected valid deepseek catalog: {catalog:?}");
        let Ok(catalog) = catalog else { return };
        assert_eq!(catalog.efforts.get("deepseek-flash").map(Vec::as_slice), Some(Reasoning::CHOICES_OFF_ONLY));
        assert_eq!(catalog.efforts.get("deepseek-v4-pro").map(Vec::as_slice), Some(Reasoning::CHOICES_OFF_ONLY));
        assert_eq!(catalog.efforts.get("deepseek-high-only").map(Vec::as_slice), Some(Reasoning::CHOICES_OFF_ONLY));
        assert_eq!(catalog.efforts.get("deepseek-reasoner").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(catalog.efforts.get("deepseek-none").map(Vec::as_slice), Some(&[][..]));

        let mut p = super::Provider::new("DeepSeek", ApiKind::OpenAiCompletions, "https://api.deepseek.com/v1");
        p.models = catalog.models;
        p.model_efforts = catalog.efforts;
        for level in [Reasoning::High, Reasoning::Low, Reasoning::Medium] {
            p.reasoning = level;
            assert_eq!(p.effective_reasoning("deepseek-flash"), Some(Reasoning::Auto), "{level:?}");
        }
        p.reasoning = Reasoning::Off;
        assert_eq!(p.effective_reasoning("deepseek-flash"), Some(Reasoning::Off));
        assert_eq!(p.effective_reasoning("deepseek-reasoner"), None);
    }

    #[test]
    fn catalog_in_reads_opencode_capabilities_reasoning_effort() {
        let list = json!({"data": [
            {"id": "deepseek-v4.1-flash", "capabilities": {"reasoning": {"supported": true, "effort": ["none", "low", "high", "max"]}}},
            {"id": "glm-5.4", "capabilities": {"reasoning": {"supported": true, "effort": ["none", "low", "medium", "high"]}}},
            {"id": "gpt-5.4-pro", "capabilities": {"reasoning": {"supported": true, "effort": ["medium", "high"]}}},
            {"id": "gpt-5.4", "capabilities": {"reasoning": {"supported": true, "effort": ["none", "low", "medium", "high", "xhigh"]}}},
            {"id": "kimi-k3", "capabilities": {"reasoning": {"supported": true, "effort": ["max"]}}},
            {"id": "big-pickle", "capabilities": {"reasoning": {"supported": true}}},
            {"id": "jev-1.13", "capabilities": {"reasoning": {"supported": false, "effort": ["low", "high"]}}},
        ]});
        let catalog = catalog_in(&list, ApiKind::OpenAiCompletions);
        assert!(catalog.is_ok(), "expected valid opencode catalog: {catalog:?}");
        let Ok(catalog) = catalog else { return };
        assert_eq!(catalog.efforts.get("deepseek-v4.1-flash").map(Vec::as_slice), Some(Reasoning::CHOICES_NO_MEDIUM));
        assert_eq!(catalog.efforts.get("glm-5.4").map(Vec::as_slice), Some(Reasoning::CHOICES));
        assert_eq!(catalog.efforts.get("gpt-5.4-pro").map(Vec::as_slice), Some(Reasoning::CHOICES_MEDIUM_HIGH));
        assert_eq!(catalog.efforts.get("gpt-5.4").map(Vec::as_slice), Some(Reasoning::CHOICES));
        assert_eq!(catalog.efforts.get("kimi-k3").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(catalog.efforts.get("big-pickle").map(Vec::as_slice), Some(&[][..]));
        assert_eq!(catalog.efforts.get("jev-1.13").map(Vec::as_slice), Some(&[][..]));
    }
}
