//! The agent's settings: connected providers, the chosen model and how much the agent may do on
//! its own. Stored in `agents.json` beside the app's preferences, readable only by the user (it
//! holds API keys).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Which wire dialect a provider speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApiKind {
    #[default]
    OpenAiCompletions,
    AnthropicMessages,
    /// The person's own Claude Code install (`claude`), signed in with their Claude plan.
    ClaudeCode,
    /// The person's own Codex install (`codex`), signed in with their ChatGPT plan.
    Codex,
    /// The person's own OpenCode install (`opencode`), with the providers it is signed in to.
    OpenCode,
}

impl ApiKind {
    pub fn label(self) -> &'static str {
        match self {
            ApiKind::OpenAiCompletions => "OpenAI Completions",
            ApiKind::AnthropicMessages => "Anthropic Messages",
            ApiKind::ClaudeCode => "Claude Code",
            ApiKind::Codex => "Codex",
            ApiKind::OpenCode => "OpenCode",
        }
    }

    /// Whether requests go through an installed command-line agent rather than an HTTP endpoint.
    pub fn is_cli(self) -> bool {
        matches!(self, ApiKind::ClaudeCode | ApiKind::Codex | ApiKind::OpenCode)
    }

    /// The program a command-line connection runs.
    pub fn program(self) -> Option<&'static str> {
        match self {
            ApiKind::ClaudeCode => Some("claude"),
            ApiKind::Codex => Some("codex"),
            ApiKind::OpenCode => Some("opencode"),
            ApiKind::OpenAiCompletions | ApiKind::AnthropicMessages => None,
        }
    }
}

/// How much a reasoning model may think before answering (OpenAI-compatible endpoints; the
/// Anthropic adapter leaves its provider default alone).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Reasoning {
    #[default]
    Auto,
    /// No reasoning (`"none"`): what some reasoning models require to call tools on Chat
    /// Completions.
    Off,
    Low,
    Medium,
    High,
}

impl Reasoning {
    pub fn label(self) -> &'static str {
        match self {
            Reasoning::Auto => "Auto",
            Reasoning::Off => "None",
            Reasoning::Low => "Low",
            Reasoning::Medium => "Medium",
            Reasoning::High => "High",
        }
    }

    /// The `reasoning_effort` value, `None` for Auto (the provider's own default).
    pub fn effort(self) -> Option<&'static str> {
        match self {
            Reasoning::Auto => None,
            Reasoning::Off => Some("none"),
            Reasoning::Low => Some("low"),
            Reasoning::Medium => Some("medium"),
            Reasoning::High => Some("high"),
        }
    }

    pub const CHOICES: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::Medium, Reasoning::High];
}

/// How much the agent does without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    /// Canvas edits run at once; anything that reads or writes a file, or reaches the network,
    /// waits for the person's Allow.
    #[default]
    AskFiles,
    /// Everything runs at once. File access is confined only when the app was started with
    /// automation roots; a window opened normally has none.
    Auto,
}

/// One connected model endpoint.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    pub name: String,
    #[serde(default)]
    pub kind: ApiKind,
    /// The API root, e.g. `https://opencode.ai/zen/go/v1`; the adapter adds `/chat/completions`
    /// or `/messages`.
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub model: String,
    /// Model ids seen from this endpoint (`/models`), for the picker.
    #[serde(default)]
    pub models: Vec<String>,
    /// The model's limits, in tokens.
    #[serde(default = "default_context")]
    pub context_window: u32,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    /// The output limit an OpenAI-compatible request asks for (`max_tokens`). Set for a request
    /// only from the limit the endpoint reports for the model, so an endpoint that reports none
    /// (and may refuse the field) never gets it; never stored.
    #[serde(skip)]
    pub output_limit: Option<u32>,
    /// Whether the model reads images (screenshots of the canvas).
    #[serde(default = "default_true")]
    pub vision: bool,
    /// Reasoning effort, where the endpoint supports one.
    #[serde(default)]
    pub reasoning: Reasoning,
    /// What the endpoint charges, in US dollars per million tokens; 0 leaves the estimate out.
    #[serde(default)]
    pub price_in: f64,
    #[serde(default)]
    pub price_out: f64,
}

fn default_context() -> u32 {
    128_000
}

fn default_max_tokens() -> u32 {
    8_192
}

fn default_true() -> bool {
    true
}

impl std::fmt::Debug for Provider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("api_key", &if self.api_key.is_empty() { "" } else { "<hidden>" })
            .field("model", &self.model)
            .field("models", &self.models)
            .field("context_window", &self.context_window)
            .field("max_tokens", &self.max_tokens)
            .field("output_limit", &self.output_limit)
            .field("vision", &self.vision)
            .field("reasoning", &self.reasoning)
            .field("price_in", &self.price_in)
            .field("price_out", &self.price_out)
            .finish()
    }
}

impl Provider {
    pub fn new(name: &str, kind: ApiKind, base_url: &str) -> Self {
        Self {
            name: name.to_string(),
            kind,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: String::new(),
            model: String::new(),
            models: Vec::new(),
            context_window: default_context(),
            max_tokens: default_max_tokens(),
            output_limit: None,
            vision: true,
            reasoning: Reasoning::Auto,
            price_in: 0.0,
            price_out: 0.0,
        }
    }

    /// The endpoint a request goes to.
    pub fn endpoint(&self) -> String {
        let root = self.base_url.trim_end_matches('/');
        match self.kind {
            ApiKind::OpenAiCompletions => format!("{root}/chat/completions"),
            ApiKind::AnthropicMessages => format!("{root}/messages"),
            ApiKind::ClaudeCode | ApiKind::Codex | ApiKind::OpenCode => String::new(),
        }
    }

    /// Whether enough is filled in to send a request. A command-line connection needs nothing:
    /// an empty model means that program's own default.
    pub fn ready(&self) -> bool {
        self.kind.is_cli() || (!self.base_url.trim().is_empty() && !self.model.trim().is_empty())
    }

    /// The model as the panel shows it.
    pub fn model_label(&self) -> &str {
        if self.model.trim().is_empty() { "Default model" } else { self.model.as_str() }
    }

    /// A connection to the preset, with its model filled in later by [`pick_model`].
    pub fn from_preset(preset: &Preset) -> Self {
        Self::new(preset.name, preset.kind, preset.base_url)
    }

    /// A connection to an endpoint the person types in, one that speaks the Chat Completions
    /// dialect: a model server on this computer, a company gateway or any compatible service.
    /// `url` is the API root; a pasted request address (`.../chat/completions` or `.../models`)
    /// is cut back to it, looking at the path only, so a host named `models` stays. `key` may be
    /// empty for a server that needs none, and `model` may be empty when the server lists its
    /// models. The connection is named after its scheme, host and path, so two API roots on one
    /// host (`/api/v1` and `/api/v2`) are two connections.
    pub fn custom(url: &str, key: &str, model: &str) -> Result<Self, AddressError> {
        let url = url.trim();
        let lower = url.to_ascii_lowercase();
        let Some(scheme_len) = ["http://", "https://"].iter().find(|s| lower.starts_with(**s)).map(|s| s.len()) else {
            return Err(AddressError::NotWeb);
        };
        let (scheme, rest) = url.split_at(scheme_len);
        // A query or fragment would end up inside the paths the adapter appends.
        if rest.contains(['?', '#']) {
            return Err(AddressError::QueryOrFragment);
        }
        let authority_len = rest.find('/').unwrap_or(rest.len());
        let (authority, mut path) = rest.split_at(authority_len);
        if authority.is_empty() {
            return Err(AddressError::NoHost);
        }
        if authority.contains('@') {
            return Err(AddressError::Credentials);
        }
        if !valid_authority(authority) {
            return Err(AddressError::Malformed);
        }
        // At most one request suffix: `/models/chat/completions` is a request to the root `/models`.
        path = path.trim_end_matches('/');
        for tail in ["/chat/completions", "/models"] {
            if path.len() >= tail.len() && path.to_ascii_lowercase().ends_with(tail) {
                path = path[..path.len() - tail.len()].trim_end_matches('/');
                break;
            }
        }
        let root = format!("{scheme}{authority}{path}");
        // What the HTTP client would refuse later (a space in the path, say) is refused now, before
        // the address is saved.
        if root.parse::<ureq::http::Uri>().is_err() {
            return Err(AddressError::Malformed);
        }
        let name = format!("{}{authority}{path}", scheme.to_ascii_lowercase());
        let mut p = Self::new(&name, ApiKind::OpenAiCompletions, &root);
        p.api_key = key.trim().to_string();
        p.model = model.trim().to_string();
        Ok(p)
    }

    /// A connection to an installed command-line agent.
    pub fn from_cli(cli: &CliPreset) -> Self {
        let mut p = Self::new(cli.name, cli.kind, "");
        p.models = cli.models.iter().map(|m| m.to_string()).collect();
        p
    }
}

/// Why a typed-in endpoint address ([`Provider::custom`]) can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// It doesn't start with `http://` or `https://`.
    NotWeb,
    NoHost,
    /// It carries a user name or key (`https://user:key@host`), which belongs in the key field.
    Credentials,
    /// It has a query or fragment (`?` or `#`).
    QueryOrFragment,
    /// The host, the port or the path has a character an address can't carry (a space, say).
    Malformed,
}

/// Whether the authority (the part after the scheme, up to the path) is a host name, an IPv4
/// address or a bracketed IPv6 address, with an optional all-digit port.
fn valid_authority(authority: &str) -> bool {
    let (host, port) = match authority.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((v6, after)) => {
                let ok = !v6.is_empty() && v6.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.');
                (if ok { "v6" } else { "" }, after.strip_prefix(':').or(if after.is_empty() { Some("") } else { None }))
            }
            None => ("", None),
        },
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, Some("")),
        },
    };
    let host_ok = host == "v6" || (!host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_')));
    let has_port = authority.rsplit_once(':').is_some_and(|(_, p)| !p.contains(']')) || authority.ends_with(':');
    let port_ok = match port {
        Some("") => !has_port,
        Some(p) => p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()),
        None => false,
    };
    host_ok && port_ok
}

/// A provider the person connects with an API key (or nothing, for a local server); the model is
/// picked from the endpoint's list.
pub struct Preset {
    pub name: &'static str,
    pub kind: ApiKind,
    pub base_url: &'static str,
    /// One line under the name on the connection card.
    pub blurb: &'static str,
    /// Where the person gets a key; `None` for a local server, which needs none.
    pub key_url: Option<&'static str>,
    /// Model ids (or parts of them) to choose first, in order, after the list arrives.
    pub prefer: &'static [&'static str],
}

impl Preset {
    pub fn needs_key(&self) -> bool {
        self.key_url.is_some()
    }
}

pub const PRESETS: &[Preset] = &[
    Preset {
        name: "Anthropic",
        kind: ApiKind::AnthropicMessages,
        base_url: "https://api.anthropic.com/v1",
        blurb: "Claude models with an API key",
        key_url: Some("https://console.anthropic.com/settings/keys"),
        prefer: &["claude-sonnet", "claude-opus"],
    },
    Preset {
        name: "OpenAI",
        kind: ApiKind::OpenAiCompletions,
        base_url: "https://api.openai.com/v1",
        blurb: "GPT models with an API key",
        key_url: Some("https://platform.openai.com/api-keys"),
        prefer: &["gpt-5", "gpt-4.1"],
    },
    Preset {
        name: "OpenCode Go",
        kind: ApiKind::OpenAiCompletions,
        base_url: "https://opencode.ai/zen/go/v1",
        blurb: "Open models on the OpenCode Go plan",
        key_url: Some("https://opencode.ai/auth"),
        prefer: &["kimi-k3", "glm-5", "qwen", "deepseek"],
    },
    Preset {
        name: "OpenCode Zen",
        kind: ApiKind::OpenAiCompletions,
        base_url: "https://opencode.ai/zen/v1",
        blurb: "Pay-as-you-go models from OpenCode",
        key_url: Some("https://opencode.ai/auth"),
        prefer: &["claude-sonnet", "gpt-5", "kimi"],
    },
    Preset {
        name: "OpenRouter",
        kind: ApiKind::OpenAiCompletions,
        base_url: "https://openrouter.ai/api/v1",
        blurb: "Many providers behind one key",
        key_url: Some("https://openrouter.ai/keys"),
        prefer: &["anthropic/claude-sonnet", "openai/gpt-5"],
    },
    Preset {
        name: "DeepSeek",
        kind: ApiKind::OpenAiCompletions,
        base_url: "https://api.deepseek.com/v1",
        blurb: "DeepSeek models with an API key",
        key_url: Some("https://platform.deepseek.com/api_keys"),
        prefer: &["deepseek-chat"],
    },
    Preset {
        name: "Ollama",
        kind: ApiKind::OpenAiCompletions,
        base_url: "http://localhost:11434/v1",
        blurb: "Models running on this computer",
        key_url: None,
        prefer: &[],
    },
    Preset {
        name: "LM Studio",
        kind: ApiKind::OpenAiCompletions,
        base_url: "http://localhost:1234/v1",
        blurb: "Models running on this computer",
        key_url: None,
        prefer: &[],
    },
];

/// An installed command-line agent the person signs in to with their own plan.
pub struct CliPreset {
    pub name: &'static str,
    pub kind: ApiKind,
    pub blurb: &'static str,
    /// How to install it, shown when it is missing.
    pub install: &'static str,
    /// How to install it on Windows, when that differs ([`CliPreset::install_command`]).
    pub install_windows: Option<&'static str>,
    /// How to sign in, shown when it is installed but signed out.
    pub login: &'static str,
    /// Models offered before the program is asked for its own list (empty: its default only).
    pub models: &'static [&'static str],
}

pub const SUBSCRIPTIONS: &[CliPreset] = &[
    CliPreset {
        name: "Claude Code",
        kind: ApiKind::ClaudeCode,
        blurb: "Use your Claude Pro or Max plan",
        install: "curl -fsSL https://claude.ai/install.sh | bash",
        install_windows: None,
        login: "claude auth login",
        models: &["sonnet", "opus", "haiku"],
    },
    CliPreset {
        name: "Codex",
        kind: ApiKind::Codex,
        blurb: "Use your ChatGPT plan",
        install: "brew install codex",
        install_windows: Some(r#"powershell -ExecutionPolicy ByPass -c "irm https://chatgpt.com/codex/install.ps1 | iex""#),
        login: "codex login",
        models: &[],
    },
    CliPreset {
        name: "OpenCode",
        kind: ApiKind::OpenCode,
        blurb: "Use the providers OpenCode is signed in to",
        install: "curl -fsSL https://opencode.ai/install | bash",
        install_windows: None,
        login: "opencode auth login",
        models: &[],
    },
];

impl CliPreset {
    /// How to install it on this computer: on Windows when `windows`, else on macOS or Linux.
    pub fn install_command(&self, windows: bool) -> &'static str {
        if windows { self.install_windows.unwrap_or(self.install) } else { self.install }
    }
}

/// The model to start with once an endpoint listed its models: the first id that matches one of
/// `prefer` (newest first, skipping small and non-chat models), else the first chat model.
pub fn pick_model(prefer: &[&str], models: &[String]) -> Option<String> {
    const NOT_CHAT: &[&str] = &["embed", "audio", "realtime", "tts", "transcribe", "moderation", "image", "search", "whisper", "dall-e"];
    const SMALL: &[&str] = &["nano", "mini", "haiku", "flash", "lite"];
    let chat: Vec<&String> = models.iter().filter(|m| !NOT_CHAT.iter().any(|n| m.to_ascii_lowercase().contains(n))).collect();
    for want in prefer {
        let mut hits: Vec<&&String> = chat.iter().filter(|m| m.contains(want)).collect();
        hits.sort_by(|a, b| b.cmp(a));
        if let Some(m) = hits.iter().find(|m| !SMALL.iter().any(|s| m.contains(s))).or(hits.first()) {
            return Some((**m).to_string());
        }
    }
    chat.iter().find(|m| !SMALL.iter().any(|s| m.contains(s))).or(chat.first()).map(|m| m.to_string())
}

/// Everything `agents.json` holds.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentsFile {
    #[serde(default)]
    pub providers: Vec<Provider>,
    /// Index into `providers`; out of range means the first.
    #[serde(default)]
    pub active: usize,
    #[serde(default)]
    pub permission: Permission,
    /// Whether the app opens on the Agent tab (the rail's Agent button was the last one used).
    #[serde(default)]
    pub panel: bool,
    /// Whether the agent looks at the canvas after a turn that changed it and fixes what it sees
    /// (models that read images only).
    #[serde(default = "default_true")]
    pub review: bool,
    /// How many versions one request builds (1: just the design, up to 3 side by side).
    #[serde(default = "one")]
    pub variants: u8,
}

fn one() -> u8 {
    1
}

impl AgentsFile {
    /// The provider requests go to.
    pub fn active(&self) -> Option<&Provider> {
        self.providers.get(self.active).or_else(|| self.providers.first())
    }

    pub fn active_mut(&mut self) -> Option<&mut Provider> {
        let i = if self.active < self.providers.len() { self.active } else { 0 };
        self.providers.get_mut(i)
    }

    /// Read the file; a missing one is an empty setup, a damaged one is an empty setup with the
    /// reason kept for the panel.
    pub fn load(path: Option<&Path>) -> (Self, Option<String>) {
        let Some(path) = path else { return (Self::default(), None) };
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), None),
            Err(e) => return (Self::default(), Some(format!("can't read {}: {e}", path.display()))),
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut f) => {
                if f.active >= f.providers.len() {
                    f.active = 0;
                }
                (f, None)
            }
            Err(e) => (Self::default(), Some(format!("{} is damaged: {e}", path.display()))),
        }
    }

    /// Write the file, readable only by the user: it holds API keys.
    pub fn save(&self, path: Option<&Path>) -> Result<(), String> {
        let Some(path) = path else { return Err("this build has no settings folder to keep providers in".into()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("can't make the settings folder: {}", e.kind()))?;
        }
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| format!("can't encode the agent settings: {e}"))?;
        write_private(path, &bytes)
    }
}

/// Write `bytes` to `path` through a temporary file, keeping the file owner-only where the
/// platform has permissions.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("can't make the settings folder: {}", e.kind()))?;
    }
    let mut tmp = path.to_path_buf();
    tmp.set_extension("json.tmp");
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp).map_err(|e| format!("can't write the file: {}", e.kind()))?;
        use std::io::Write as _;
        file.write_all(bytes).map_err(|e| format!("can't write the file: {}", e.kind()))?;
        file.flush().map_err(|e| format!("can't write the file: {}", e.kind()))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("can't replace the file: {}", e.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_api_key() {
        let mut p = Provider::new("Mine", ApiKind::OpenAiCompletions, "https://example.invalid");
        p.api_key = "sk-secret-value".into();
        let shown = format!("{p:?}");
        assert!(shown.contains("<hidden>"));
        assert!(!shown.contains("sk-secret-value"));
        // No key is shown as empty, so the panel can tell it from a stored one.
        p.api_key.clear();
        let shown = format!("{p:?}");
        assert!(!shown.contains("<hidden>"));
        assert!(shown.contains("api_key: \"\""));
    }

    #[test]
    fn endpoints_follow_the_dialect() {
        let mut p = Provider::new("Go", ApiKind::OpenAiCompletions, "https://opencode.ai/zen/go/v1/");
        assert_eq!(p.endpoint(), "https://opencode.ai/zen/go/v1/chat/completions");
        p.kind = ApiKind::AnthropicMessages;
        assert_eq!(p.endpoint(), "https://opencode.ai/zen/go/v1/messages");
        assert!(!p.ready(), "no model chosen");
        p.model = "claude-haiku-5-5".into();
        assert!(p.ready());
    }

    #[test]
    fn the_first_model_is_a_capable_chat_model() {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let anthropic = ids(&["claude-haiku-5-5", "claude-opus-4-1", "claude-sonnet-4-5", "claude-sonnet-5-5"]);
        assert_eq!(pick_model(&["claude-sonnet"], &anthropic).as_deref(), Some("claude-sonnet-5-5"), "the newest preferred");
        let openai = ids(&["gpt-5-nano", "gpt-5.5", "text-embedding-3", "gpt-5-mini"]);
        assert_eq!(pick_model(&["gpt-5"], &openai).as_deref(), Some("gpt-5.5"), "not a small model");
        let local = ids(&["nomic-embed", "llama4"]);
        assert_eq!(pick_model(&[], &local).as_deref(), Some("llama4"), "not an embedding model");
        assert_eq!(pick_model(&["x"], &[]), None);
    }

    #[test]
    fn a_custom_endpoint_is_cut_back_to_its_api_root() {
        let p = Provider::custom(" http://localhost:8000/v1/chat/completions/ ", "", "qwen3").expect("a local server");
        assert_eq!(p.base_url, "http://localhost:8000/v1");
        assert_eq!(p.endpoint(), "http://localhost:8000/v1/chat/completions", "not doubled");
        assert_eq!(p.name, "http://localhost:8000/v1");
        assert_eq!(p.kind, ApiKind::OpenAiCompletions);
        assert!(p.ready(), "no key is needed once a model is typed");
        let listed = Provider::custom("https://gateway.example.test/api/v1/models", " sk-x ", "").expect("a gateway");
        assert_eq!(listed.base_url, "https://gateway.example.test/api/v1");
        assert_eq!(listed.api_key, "sk-x");
        assert!(!listed.ready(), "no model until the list answers or one is typed");
    }

    #[test]
    fn a_custom_endpoint_needs_a_web_address_without_credentials() {
        assert_eq!(Provider::custom("localhost:8000/v1", "", "m").err(), Some(AddressError::NotWeb), "no scheme");
        assert_eq!(Provider::custom("ftp://host/v1", "", "m").err(), Some(AddressError::NotWeb));
        assert_eq!(Provider::custom("http:///v1", "", "m").err(), Some(AddressError::NoHost));
        assert_eq!(Provider::custom("https://user:sk-secret@host.test/v1", "", "m").err(), Some(AddressError::Credentials));
    }

    #[test]
    fn a_host_named_models_is_kept_and_only_the_path_loses_a_request_suffix() {
        let p = Provider::custom("http://models", "", "m").expect("a host named models");
        assert_eq!((p.base_url.as_str(), p.name.as_str()), ("http://models", "http://models"));
        let p = Provider::custom("https://models/v1/models", "", "m").expect("a host named models with a path");
        assert_eq!(p.base_url, "https://models/v1");
        // One suffix only: the API root itself ends in /models.
        let p = Provider::custom("http://localhost:8000/models/chat/completions", "", "m").expect("root /models");
        assert_eq!(p.base_url, "http://localhost:8000/models");
    }

    #[test]
    fn an_address_with_a_space_or_stray_character_in_its_host_is_refused() {
        for bad in [
            "http://local host:8000/v1",
            "https://gw .example/v1",
            "http://host:80 80/v1",
            "http://host:port/v1",
            "http://host:/v1",
            "http://[::1/v1",
            "http://ho\"st/v1",
        ] {
            assert_eq!(Provider::custom(bad, "", "typed-model").err(), Some(AddressError::Malformed), "{bad}");
        }
        assert_eq!(Provider::custom("http://localhost:8000/my path/v1", "", "m").err(), Some(AddressError::Malformed), "a space in the path");
        for good in [
            "http://localhost:8000/v1",
            "https://gw.example.test/v1",
            "http://127.0.0.1:11434/v1",
            "http://[::1]:8000/v1",
            "http://[::1]/v1",
            "http://my_host-1.local/v1",
            "http://models",
        ] {
            assert!(Provider::custom(good, "", "m").is_ok(), "{good}");
        }
    }

    #[test]
    fn an_address_with_a_query_or_fragment_is_refused() {
        assert_eq!(Provider::custom("http://localhost:8000/v1?key=1", "", "m").err(), Some(AddressError::QueryOrFragment));
        assert_eq!(Provider::custom("http://localhost:8000/v1#top", "", "m").err(), Some(AddressError::QueryOrFragment));
        assert_eq!(Provider::custom("http://localhost:8000/v1/models?x=1", "", "m").err(), Some(AddressError::QueryOrFragment));
    }

    #[test]
    fn two_api_roots_on_one_host_are_two_connections() {
        let v1 = Provider::custom("https://gw.example/api/v1", "", "m").expect("v1");
        let v2 = Provider::custom("https://gw.example/api/v2", "", "m").expect("v2");
        let plain = Provider::custom("http://gw.example/api/v1", "", "m").expect("http");
        assert_ne!(v1.name, v2.name, "different paths");
        assert_ne!(v1.name, plain.name, "different schemes");
        let again = Provider::custom("HTTPS://gw.example/api/v1/chat/completions", "", "other").expect("same root");
        assert_eq!(again.name, v1.name, "the same root, pasted as a request address, is the same connection");
    }

    #[test]
    fn a_command_line_connection_needs_no_model() {
        let p = Provider::from_cli(&SUBSCRIPTIONS[0]);
        assert!(p.ready());
        assert!(p.kind.is_cli());
        assert!(!p.models.is_empty());
    }

    #[test]
    fn the_install_command_fits_the_platform() {
        let codex = SUBSCRIPTIONS.iter().find(|s| s.kind == ApiKind::Codex).expect("Codex");
        assert_eq!(codex.install_command(false), "brew install codex");
        let windows = codex.install_command(true);
        assert!(windows.starts_with("powershell ") && windows.contains("https://chatgpt.com/codex/install.ps1"), "{windows}");
        assert!(!windows.contains("brew"));
        let claude = SUBSCRIPTIONS.iter().find(|s| s.kind == ApiKind::ClaudeCode).expect("Claude Code");
        assert_eq!(claude.install_command(true), claude.install, "no Windows command of its own");
    }

    #[test]
    fn settings_round_trip_through_a_private_file() {
        let dir = std::env::temp_dir().join(format!("figcraft-agent-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agents.json");
        let mut f = AgentsFile::default();
        f.providers.push(Provider::new("Go", ApiKind::OpenAiCompletions, "https://example.test/v1"));
        f.providers[0].api_key = "sk-secret".into();
        f.providers[0].model = "deepseek-v4.1-flash".into();
        f.providers[0].reasoning = Reasoning::Medium;
        f.providers[0].price_in = 1.5;
        f.providers[0].price_out = 6.0;
        f.active = 0;
        f.permission = Permission::Auto;
        f.variants = 3;
        f.save(Some(&path)).expect("saved");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).map(|m| m.permissions().mode()).unwrap_or(0);
            assert_eq!(mode & 0o777, 0o600, "the key file is owner-only");
        }
        let (back, err) = AgentsFile::load(Some(&path));
        assert!(err.is_none());
        assert_eq!(back.providers[0].api_key, "sk-secret");
        assert_eq!(back.permission, Permission::Auto);
        assert_eq!(back.providers[0].reasoning, Reasoning::Medium);
        assert_eq!(back.providers[0].price_out, 6.0);
        assert_eq!(back.variants, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_file_is_reported_not_fatal() {
        let dir = std::env::temp_dir().join(format!("figcraft-agent-bad-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("agents.json");
        std::fs::write(&path, b"{not json").expect("write");
        let (f, err) = AgentsFile::load(Some(&path));
        assert!(f.providers.is_empty());
        assert!(err.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
