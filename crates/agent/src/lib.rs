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

pub use config::{AgentsFile, ApiKind, CliPreset, PRESETS, Permission, Preset, Provider, SUBSCRIPTIONS, pick_model};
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

/// The model ids an endpoint lists (`GET {base}/models`).
pub fn list_models(provider: &Provider) -> Result<Vec<String>, String> {
    let http = http::Http::new();
    let url = format!("{}/models", provider.base_url.trim_end_matches('/'));
    if provider.kind.is_cli() {
        return cli::models(provider.kind).ok_or_else(|| format!("{} keeps its own model list", provider.kind.label()));
    }
    let mut headers: Vec<(&str, String)> = match provider.kind {
        ApiKind::AnthropicMessages => vec![("x-api-key", provider.api_key.trim().to_string()), ("anthropic-version", "2023-06-01".to_string())],
        _ => vec![("authorization", format!("Bearer {}", provider.api_key.trim()))],
    };
    if provider.api_key.trim().is_empty() {
        headers.retain(|(k, _)| *k == "anthropic-version");
    }
    let v = http.get_json(&url, &headers)?;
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
