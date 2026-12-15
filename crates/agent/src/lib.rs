//! FigCraft's in-app agent.
//!
//! Two provider dialects (OpenAI Chat Completions and Anthropic Messages), the tool-call loop on
//! top of [`figcraft_mcp`]'s tool set, and the bridge that lets the loop run on its own thread
//! while the session stays on the UI thread.
//!
//! The app shows a chat panel; the panel owns a [`Worker`], which owns an [`Agent`]. Every tool
//! call goes through [`figcraft_mcp::Backend`], so the in-app agent and an external MCP client
//! behave the same.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

pub mod anthropic;
pub mod bridge;
pub mod brief;
pub mod cli;
pub mod config;
pub mod documents;
pub mod http;
pub mod mcp_http;
pub mod neutral;
pub mod openai;
pub mod session;
pub mod skills;
pub mod sse;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::Value;

pub use config::{AddressError, AgentsFile, ApiKind, CliPreset, PRESETS, Permission, Preset, Provider, SUBSCRIPTIONS, pick_model};
pub use session::{AGENT_NAME, Agent, ChatEvent, approval, system_prompt};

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
        let skills: skills::SkillBook = Arc::new(std::sync::RwLock::new(skills::builtins()));
        let thread_skills = skills.clone();
        let alive = Arc::new(AtomicBool::new(true));
        let thread_cancel = cancel.clone();
        let thread_permission = permission.clone();
        let thread_review = review.clone();
        let thread_alive = alive.clone();
        let handle = std::thread::Builder::new().name("figcraft-agent".into()).spawn(move || {
            let _alive = Alive(thread_alive);
            let mut agent = Agent::new(provider, backend);
            agent.permission = thread_permission;
            agent.review = thread_review;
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
                    Command::Turn { text, context, images } => {
                        thread_cancel.store(false, Ordering::Relaxed);
                        match agent.run_turn_with(&text, context, images, &sink, &thread_cancel) {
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
        Self { commands, events, cancel, permission, review, skills, alive, handle: handle.ok() }
    }

    pub fn send_turn(&self, text: String, context: Option<String>) -> Result<(), String> {
        self.send_turn_with(text, context, Vec::new())
    }

    /// [`send_turn`](Self::send_turn) with images attached to the request.
    pub fn send_turn_with(&self, text: String, context: Option<String>, images: Vec<neutral::Image>) -> Result<(), String> {
        self.commands.send(Command::Turn { text, context, images }).map_err(|_| "the agent thread stopped".to_string())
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

/// The model ids an endpoint lists (`GET {base}/models`).
pub fn list_models(provider: &Provider) -> Result<Vec<String>, String> {
    list_models_with(&http::Http::new(), provider)
}

fn list_models_with(http: &http::Http, provider: &Provider) -> Result<Vec<String>, String> {
    if provider.kind.is_cli() {
        return cli::models(provider.kind).ok_or_else(|| format!("{} keeps its own model list", provider.kind.label()));
    }
    let v = fetch_models(http, provider)?;
    let mut ids: Vec<String> = v
        .get("data")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_string)).collect())
        .unwrap_or_default();
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err("the endpoint listed no models; type the model id instead".into());
    }
    Ok(ids)
}

/// Connect to an endpoint the person typed in ([`Provider::custom`]): ask it for its models and
/// settle the connection with [`settle_custom`].
pub fn try_custom(provider: Provider) -> Result<(Provider, Option<String>), String> {
    // A short question: a server that stalls answering ends the check within the deadline, and a
    // typed model then reaches the same fallback as a missing list.
    let listed = list_models_with(&http::Http::with_deadline(CUSTOM_CHECK_DEADLINE), &provider);
    settle_custom(provider, listed)
}

/// How long the custom endpoint check waits for the server's model list.
const CUSTOM_CHECK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// What connecting to a typed-in endpoint comes to once its model list answered. A list fills the
/// picker and, when no model was typed, chooses one. Many compatible servers have no list, or a
/// broken one, so without it the model typed by hand is used, with the reason kept for the panel
/// (`Some`). A refused key, or no list and no typed model, is an error.
pub fn settle_custom(mut provider: Provider, listed: Result<Vec<String>, String>) -> Result<(Provider, Option<String>), String> {
    match listed {
        Ok(models) => {
            if provider.model.is_empty() {
                provider.model = pick_model(&[], &models).unwrap_or_default();
            }
            provider.models = models;
            Ok((provider, None))
        }
        Err(e) if e.starts_with("401") || e.starts_with("403") => Err(e),
        Err(e) if provider.model.is_empty() => Err(e),
        Err(e) => Ok((provider, Some(e))),
    }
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
mod custom_endpoint_tests {
    use super::{Provider, settle_custom};

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_listed_model_is_chosen_only_when_none_was_typed() {
        let (p, note) = settle_custom(Provider::custom("http://127.0.0.1:9/v1", "", "").unwrap(), Ok(ids(&["embed-small", "chat-large"]))).unwrap();
        assert_eq!(p.model, "chat-large");
        assert!(p.models.len() > 1 && note.is_none());
        let typed = Provider::custom("http://127.0.0.1:9/v1", "", "my-alias").unwrap();
        let (p, _) = settle_custom(typed, Ok(ids(&["chat-large"]))).unwrap();
        assert_eq!(p.model, "my-alias", "a server may take ids it doesn't list");
    }

    /// A local server that answers every request with `status` and `body`, as a model server
    /// without (or with) a model list does.
    fn server(status: &'static str, body: &'static str) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                    line.clear();
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{addr}/v1")
    }

    #[test]
    fn a_server_without_a_model_list_connects_with_the_typed_model() {
        let base = server("404 Not Found", r#"{"error": {"message": "no such route"}}"#);
        let (p, note) = super::try_custom(Provider::custom(&base, "", "local-model").unwrap()).unwrap();
        assert_eq!(p.model, "local-model");
        assert!(note.is_some_and(|n| n.contains("404")));
        assert!(super::try_custom(Provider::custom(&base, "", "").unwrap()).is_err(), "no list and no model");
        let listing = server("200 OK", r#"{"data": [{"id": "served-model"}]}"#);
        let (p, note) = super::try_custom(Provider::custom(&listing, "", "").unwrap()).unwrap();
        assert_eq!((p.model.as_str(), note), ("served-model", None));
    }

    /// A local server that answers with the given status, announces a longer body than it sends and
    /// hangs up, so reading the answer fails (a body of bad UTF-8 is read without error: ureq replaces
    /// the bytes).
    fn server_with_unreadable_body(status: &'static str) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 && line != "\r\n" {
                    line.clear();
                }
                let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: 4096\r\nconnection: close\r\n\r\n");
                let _ = stream.write_all(b"{\"error\"");
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        });
        format!("http://{addr}/v1")
    }

    #[test]
    fn a_refused_key_is_rejected_even_when_its_answer_cannot_be_read() {
        for status in ["401 Unauthorized", "403 Forbidden"] {
            let base = server_with_unreadable_body(status);
            let typed = Provider::custom(&base, "wrong", "typed-model").unwrap();
            let err = super::try_custom(typed).expect_err("a refused key never connects, typed model or not");
            assert!(err.starts_with(&status[..3]), "{err}");
            assert!(err.contains("reading the answer failed"), "the answer itself could not be read: {err}");
        }
    }

    #[test]
    fn a_refused_key_is_not_taken_for_a_missing_list() {
        let typed = Provider::custom("https://gw.example.test/v1", "wrong", "m").unwrap();
        assert!(settle_custom(typed.clone(), Err("401: invalid key".into())).is_err());
        assert!(settle_custom(typed, Err("403: forbidden".into())).is_err());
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
