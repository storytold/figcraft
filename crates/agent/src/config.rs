//! The agent's settings: connected providers, the chosen model and how much the agent may do on
//! its own. Stored in `agents.json` beside the app's preferences, readable only by the user (it
//! holds API keys).

use std::collections::BTreeMap;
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

    /// The command-line agent this connection runs (craft-agent's name for it).
    pub fn cli_kind(self) -> Option<craft_agent::CliKind> {
        match self {
            ApiKind::ClaudeCode => Some(craft_agent::CliKind::ClaudeCode),
            ApiKind::Codex => Some(craft_agent::CliKind::Codex),
            ApiKind::OpenCode => Some(craft_agent::CliKind::OpenCode),
            ApiKind::OpenAiCompletions | ApiKind::AnthropicMessages => None,
        }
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

impl From<craft_agent::CliKind> for ApiKind {
    fn from(kind: craft_agent::CliKind) -> Self {
        match kind {
            craft_agent::CliKind::ClaudeCode => ApiKind::ClaudeCode,
            craft_agent::CliKind::Codex => ApiKind::Codex,
            craft_agent::CliKind::OpenCode => ApiKind::OpenCode,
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

    /// Reasoning effort choices excluding [`Reasoning::Off`] (`"none"`), for reasoning models
    /// whose API accepts `low`/`medium`/`high` but rejects `"none"`.
    pub const CHOICES_NO_OFF: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::Low, Reasoning::Medium, Reasoning::High];

    /// Reasoning effort choices for models that accept `medium` and `high` (e.g. `gpt-5.2-pro`).
    pub const CHOICES_MEDIUM_HIGH: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::Medium, Reasoning::High];

    /// Reasoning effort choices for models that accept `"none"`, `"low"`, and `"high"` without a
    /// distinct `"medium"` level (e.g. DeepSeek V4 / Flash where `"medium"` is an alias for `"high"`).
    pub const CHOICES_NO_MEDIUM: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High];

    /// Reasoning effort choices for Chat Completions models that only accept `"none"` with
    /// function tools (e.g. direct OpenAI GPT-6 Sol, Luna, and Terra).
    pub const CHOICES_OFF_ONLY: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::Off];

    /// Reasoning effort choices for models that only accept `high` (e.g. `gpt-5-pro`).
    pub const CHOICES_HIGH_ONLY: &'static [Reasoning] = &[Reasoning::Auto, Reasoning::High];
}

/// How much the agent does without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Permission {
    /// Canvas edits run at once; anything that reads or writes a file, or reaches the network,
    /// waits for the person's Allow.
    #[default]
    AskFiles,
    /// Everything runs at once. Files open from and save to the agent folders only (Preferences ›
    /// AI agents), or the automation roots the app was started with (#3866).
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
    /// Per-model thinking effort choices advertised by the endpoint's `/models` catalog (OpenRouter
    /// `supported_parameters`/`reasoning.supported_efforts`, DeepSeek `effort.supported_levels`, and
    /// OpenCode `capabilities.reasoning.effort`).
    ///
    /// A present key is authoritative (an empty `Vec` means the catalog reports no
    /// `reasoning_effort` support for that model); absent keys fall back to model-id heuristics.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_efforts: BTreeMap<String, Vec<Reasoning>>,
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
            .field("model_efforts", &self.model_efforts)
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
            model_efforts: BTreeMap::new(),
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

    /// Configurable thinking / reasoning effort choices supported by `model_id` on this provider.
    ///
    /// Uses [`Self::model_efforts`] verbatim when the endpoint's `/models` catalog advertised
    /// capabilities for `model_id` (OpenRouter `supported_parameters`/`reasoning.supported_efforts`,
    /// DeepSeek `effort.supported_levels`, or OpenCode `capabilities.reasoning.effort`; an empty
    /// entry means no `reasoning_effort` support). Otherwise falls back to model-id heuristics:
    /// - Direct OpenAI (`api.openai.com` / `*.api.openai.com`): `Reasoning::CHOICES_OFF_ONLY` for
    ///   `gpt-5.4+`, `gpt-6-sol`, and `gpt-6-luna` (whose Chat Completions function tools require
    ///   `"none"`); `&[]` for Responses-API-only / Responses-only-tool models (`gpt-6.1-terra`,
    ///   `gpt-6.1+`/`gpt-6.2+` Sol, `gpt-6*` Astra, `gpt-5*-pro`, `gpt-5*-codex`, `o1-pro`,
    ///   `o3-pro`, and `*-deep-research`); `Reasoning::CHOICES` for `gpt-5.1`–`5.3`; and
    ///   `Reasoning::CHOICES_NO_OFF` for base `gpt-5`, `gpt-5-mini`, `gpt-5-nano`, `o1`, `o3`, and
    ///   `o4-mini`.
    /// - Direct DeepSeek (`api.deepseek.com` / `*.api.deepseek.com`): clamped to
    ///   `Reasoning::CHOICES_OFF_ONLY` when the model supports disabling thinking (`"none"`), and
    ///   `&[]` otherwise (including mandatory-thinking `deepseek-reasoner` / `deepseek-r1`),
    ///   because DeepSeek requires replaying streamed `reasoning_content` across tool-call turns
    ///   while thinking is active and the OpenAI Chat Completions adapter discards it.
    /// - Non-direct OpenAI-compatible gateways: `Reasoning::CHOICES_NO_MEDIUM` for DeepSeek V4 /
    ///   Flash (where `"medium"` is an alias for `"high"`), `Reasoning::CHOICES` for `gpt-5.1+`,
    ///   `gpt-6-sol`, `gpt-6-luna`, `gpt-6.1-terra`, `deepseek-v3.2`, `qwen3`, `kimi-k3`, `glm-5`,
    ///   `gemini-2.5` Flash, and OpenAI-compatible `claude-sonnet-4.6`/`claude-haiku-5*`,
    ///   `Reasoning::CHOICES_NO_OFF` for `o1`/`o3`/`o4-mini`, base `gpt-5`, `gpt-5.*-codex`,
    ///   `gpt-6.1-sol`, `gpt-6.2-astra`, `gpt-6*-codex`, `gpt-oss`, `gemini-2.5-pro`, `gemini-3`,
    ///   `qwen3.8-max`, and OpenAI-compatible `claude-sonnet-5.5+`/`claude-opus-5.5+`/
    ///   `claude-fable-5*`/`claude-mythos-5*`, `Reasoning::CHOICES_MEDIUM_HIGH` for `gpt-5.*-pro`,
    ///   and `Reasoning::CHOICES_HIGH_ONLY` for `gpt-5-pro`.
    /// - Non-reasoning models (`gpt-4.1`, `gpt-4o`, `*-chat`, `*-coder`, `*-instruct`, `*-embed`,
    ///   `*-rerank`, `*-safeguard`, `*-search`, `*-audio`, `*-realtime`, `*-transcribe`, `*-tts`,
    ///   `*-image`, `*-deep-research`, `gpt-6*-cyber`, earlier `claude-*`, `deepseek-chat`) and
    ///   providers whose adapter does not forward effort (Anthropic Messages, and CLI subscriptions
    ///   until upstream CLI reasoning forwarding lands) return `&[]`.
    pub fn model_thinking_choices(&self, model_id: &str) -> &[Reasoning] {
        if self.kind != ApiKind::OpenAiCompletions {
            return &[];
        }
        let trimmed = model_id.trim();
        if trimmed.is_empty() {
            return &[];
        }
        let direct_deepseek = is_direct_deepseek(&self.base_url);
        if let Some(choices) = self.model_efforts.get(trimmed) {
            return if direct_deepseek { clamp_off_only(choices) } else { choices.as_slice() };
        }
        let choices = model_thinking_fallback(trimmed, is_direct_openai(&self.base_url));
        if direct_deepseek { clamp_off_only(choices) } else { choices }
    }

    /// The active reasoning effort for `model_id`, or `None` when `model_id` has no configurable
    /// thinking effort choices. Falls back to [`Reasoning::Auto`] when the stored value is not
    /// in [`Self::model_thinking_choices`].
    pub fn effective_reasoning(&self, model_id: &str) -> Option<Reasoning> {
        let choices = self.model_thinking_choices(model_id);
        if choices.is_empty() {
            return None;
        }
        if choices.contains(&self.reasoning) { Some(self.reasoning) } else { Some(Reasoning::Auto) }
    }

    /// Whether this connection targets DeepSeek's own API host (`api.deepseek.com` or regional
    /// `*.api.deepseek.com`).
    pub(crate) fn is_direct_deepseek(&self) -> bool {
        is_direct_deepseek(&self.base_url)
    }

    /// A connection to the preset, with its model filled in later by [`pick_model`].
    pub fn from_preset(preset: &Preset) -> Self {
        Self::new(preset.name, preset.kind, preset.base_url)
    }

    /// A connection to an installed command-line agent.
    pub fn from_cli(cli: &CliPreset) -> Self {
        let mut p = Self::new(cli.name, cli.kind, "");
        p.models = cli.models.iter().map(|m| m.to_string()).collect();
        p
    }
}

fn is_non_reasoning_base(base: &str) -> bool {
    base.is_empty()
        || base.contains("-chat")
        || base.contains("-coder")
        || base.contains("-instruct")
        || base.contains("-embed")
        || base.contains("-rerank")
        || base.contains("-safeguard")
        || base.contains("-search")
        || base.contains("-audio")
        || base.contains("-realtime")
        || base.contains("-transcribe")
        || base.contains("-tts")
        || base.contains("-image")
        || base.starts_with("o1-mini")
        || base.starts_with("o1-preview")
}

fn parse_major_minor(ver: &str) -> Option<(u32, u32)> {
    let major_len = ver.bytes().take_while(u8::is_ascii_digit).count();
    if major_len == 0 {
        return None;
    }
    let major = ver[..major_len].parse::<u32>().ok()?;
    let rest = &ver[major_len..];
    let minor = if let Some(after) = rest.strip_prefix('.') {
        let len = after.bytes().take_while(u8::is_ascii_digit).count();
        (len > 0).then(|| after[..len].parse::<u32>().ok()).flatten().unwrap_or(0)
    } else if let Some(after) = rest.strip_prefix('-') {
        let len = after.bytes().take_while(u8::is_ascii_digit).count();
        // Only 1-2 digit segments are minor versions; longer ones (e.g. `20261221`) are dates.
        (1..=2).contains(&len).then(|| after[..len].parse::<u32>().ok()).flatten().unwrap_or(0)
    } else {
        0
    };
    Some((major, minor))
}

fn claude_openai_compat_choices(base: &str) -> &'static [Reasoning] {
    if let Some(ver) = base.strip_prefix("claude-fable-").or_else(|| base.strip_prefix("claude-mythos-")) {
        return if parse_major_minor(ver).is_some_and(|(maj, _)| maj >= 5) { Reasoning::CHOICES_NO_OFF } else { &[] };
    }
    if let Some(ver) = base.strip_prefix("claude-haiku-") {
        return if parse_major_minor(ver).is_some_and(|(maj, _)| maj >= 5) { Reasoning::CHOICES } else { &[] };
    }
    if let Some(ver) = base.strip_prefix("claude-sonnet-").or_else(|| base.strip_prefix("claude-opus-")) {
        let Some((major, minor)) = parse_major_minor(ver) else { return &[] };
        if major > 5 || (major == 5 && minor >= 5) {
            return Reasoning::CHOICES_NO_OFF;
        }
        if major == 5 || (major == 4 && minor >= 6) {
            return Reasoning::CHOICES;
        }
    }
    &[]
}

fn host_matches(base_url: &str, domain: &str) -> bool {
    let trimmed = base_url.trim();
    let after_scheme = trimmed
        .split_once("://")
        .and_then(|(scheme, rest)| (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")).then_some(rest))
        .unwrap_or(trimmed);
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or(after_scheme);
    let hostport = authority.rsplit('@').next().unwrap_or(authority);
    let host = hostport.split(':').next().unwrap_or(hostport).trim_end_matches('.').to_ascii_lowercase();
    host == domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.'))
}

fn is_direct_openai(base_url: &str) -> bool {
    host_matches(base_url, "api.openai.com")
}

fn is_direct_deepseek(base_url: &str) -> bool {
    host_matches(base_url, "api.deepseek.com")
}

fn clamp_off_only(choices: &[Reasoning]) -> &'static [Reasoning] {
    if choices.contains(&Reasoning::Off) { Reasoning::CHOICES_OFF_ONLY } else { &[] }
}

fn gpt5_model_choices(rest: &str, has_prefix: &dyn Fn(&str) -> bool, direct_openai: bool) -> Option<&'static [Reasoning]> {
    if let Some(after_dot) = rest.strip_prefix('.') {
        let Some((minor, _)) = parse_major_minor(after_dot) else {
            return Some(&[]);
        };
        if after_dot.contains("-pro") {
            return Some(if direct_openai { &[] } else { Reasoning::CHOICES_MEDIUM_HIGH });
        }
        if after_dot.contains("-codex") {
            return Some(if direct_openai { &[] } else { Reasoning::CHOICES_NO_OFF });
        }
        if minor == 0 {
            return Some(Reasoning::CHOICES_NO_OFF);
        }
        if direct_openai && minor >= 4 {
            return Some(Reasoning::CHOICES_OFF_ONLY);
        }
        return Some(Reasoning::CHOICES);
    }
    if has_prefix("gpt-5-pro") {
        return Some(if direct_openai { &[] } else { Reasoning::CHOICES_HIGH_ONLY });
    }
    if has_prefix("gpt-5-codex") {
        return Some(if direct_openai { &[] } else { Reasoning::CHOICES_NO_OFF });
    }
    if rest.is_empty() || rest.starts_with('-') {
        return Some(Reasoning::CHOICES_NO_OFF);
    }
    None
}

fn gpt6_model_choices(base: &str, has_prefix: &dyn Fn(&str) -> bool, direct_openai: bool) -> &'static [Reasoning] {
    if base.contains("-cyber") {
        return &[];
    }
    if direct_openai {
        // Direct OpenAI Chat Completions only accepts `"none"` with function tools on base
        // `gpt-6-sol` and `gpt-6-luna`; other GPT-6 tiers require the Responses API for tools.
        if !base.contains("-pro") && !base.contains("-codex") && !base.contains("-astra") && (has_prefix("gpt-6-sol") || has_prefix("gpt-6-luna")) {
            return Reasoning::CHOICES_OFF_ONLY;
        }
        return &[];
    }
    // Non-direct gateways keep full choices (and retry with `"none"` if needed).
    if base.contains("-astra") || base.contains("-pro") || base.contains("-codex") {
        return Reasoning::CHOICES_NO_OFF;
    }
    if has_prefix("gpt-6-sol") || has_prefix("gpt-6-luna") || has_prefix("gpt-6.1-terra") {
        return Reasoning::CHOICES;
    }
    if base.contains("-sol") {
        return Reasoning::CHOICES_NO_OFF;
    }
    Reasoning::CHOICES
}

fn gpt_model_choices(base: &str, has_prefix: &dyn Fn(&str) -> bool, direct_openai: bool) -> Option<&'static [Reasoning]> {
    if let Some(rest) = base.strip_prefix("gpt-5") {
        return gpt5_model_choices(rest, has_prefix, direct_openai);
    }
    if has_prefix("gpt-6") {
        return Some(gpt6_model_choices(base, has_prefix, direct_openai));
    }
    None
}

fn model_thinking_fallback(model_id: &str, direct_openai: bool) -> &'static [Reasoning] {
    let id = model_id.to_ascii_lowercase();
    let bare = id.rsplit('/').next().unwrap_or(&id);
    let base = bare.split(':').next().unwrap_or(bare);
    if is_non_reasoning_base(base) {
        return &[];
    }
    let has_prefix = |p: &str| base.strip_prefix(p).is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '.', '_']));
    if has_prefix("o1") || has_prefix("o3") || has_prefix("o4") {
        if base.contains("-deep-research") || (direct_openai && base.contains("-pro")) {
            return &[];
        }
        return Reasoning::CHOICES_NO_OFF;
    }
    if let Some(choices) = gpt_model_choices(base, &has_prefix, direct_openai) {
        return choices;
    }
    if base.starts_with("claude-") {
        return claude_openai_compat_choices(base);
    }
    if has_prefix("deepseek-r1")
        || has_prefix("deepseek-reasoner")
        || has_prefix("qwq")
        || has_prefix("gpt-oss")
        || has_prefix("gemini-2.5-pro")
        || has_prefix("gemini-3")
        || has_prefix("qwen3.8-max")
        || base.contains("-thinking")
    {
        return Reasoning::CHOICES_NO_OFF;
    }
    if has_prefix("deepseek-flash") || has_prefix("deepseek-v4") {
        return Reasoning::CHOICES_NO_MEDIUM;
    }
    if has_prefix("deepseek-v3.2") || has_prefix("qwen3") || has_prefix("kimi-k3") || has_prefix("glm-5") || has_prefix("gemini-2.5") {
        return Reasoning::CHOICES;
    }
    &[]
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
    fn thinking_effort_choices_follow_provider_kind_and_model_id() {
        let mut p = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
        let full = [
            "gpt-5.5",
            "openai/gpt-5.5",
            "gpt-6-sol",
            "gpt-6-sol-2026-08-01",
            "openai/gpt-6-sol",
            "gpt-6-luna",
            "gpt-6.1-terra",
            "gemini-2.5-flash",
            "anthropic/claude-sonnet-4.6",
            "anthropic/claude-haiku-5.5",
            "anthropic/claude-sonnet-5",
            "anthropic/claude-sonnet-5-20261221",
        ];
        let no_medium = ["deepseek-flash", "deepseek/deepseek-flash", "deepseek-v4.1-flash"];
        // Models that reject "none" omit Reasoning::Off.
        let no_off = [
            "gpt-6.2-astra",
            "openai/gpt-6.2-astra",
            "gpt-6.3-astra",
            "gpt-6.1-sol",
            "openai/gpt-6.1-sol",
            "gpt-6.2-sol",
            "o3",
            "o4-mini",
            "gpt-5",
            "gpt-5-mini",
            "gpt-5.1-codex",
            "gpt-oss:20b",
            "openai/gpt-oss-120b",
            "gemini-3-pro",
            "gemini-3-flash-preview",
            "google/gemini-3-pro-preview",
            "gemini-2.5-pro",
            "anthropic/claude-sonnet-5.6",
            "anthropic/claude-opus-5.6",
            "anthropic/claude-fable-5",
            "anthropic/claude-mythos-5",
            "qwen/qwen3.8-max-prime",
        ];
        // GPT-5 Pro only accepts High; GPT-5.* Pro variants accept Medium and High (including dated/namespaced IDs).
        let medium_high = [
            "gpt-5.2-pro",
            "gpt-5.2-pro-2025-12-11",
            "openai/gpt-5.2-pro-2025-12-11",
            "gpt-5.4-pro",
            "gpt-5.4-pro-2026-01-15",
            "openai/gpt-5.4-pro",
            "gpt-5.5-pro",
            "openai/gpt-5.5-pro-2026-05-01",
        ];
        let none = [
            "gpt-4.1",
            "gpt-4.1-mini",
            "gpt-4o",
            "gpt-5-chat-latest",
            "deepseek-chat",
            "anthropic/claude-sonnet-4.5",
            "qwen/qwen3-coder",
            "qwen/qwen3-coder-next",
            "qwen/qwen3-vl-30b-a3b-instruct",
            "openai/gpt-oss-safeguard-20b",
            "openai/gpt-6.2-cyber",
            "",
            "   ",
        ];
        let cases: &[(&[&str], &[Reasoning])] = &[
            (&full, Reasoning::CHOICES),
            (&no_medium, Reasoning::CHOICES_NO_MEDIUM),
            (&no_off, Reasoning::CHOICES_NO_OFF),
            (&["gpt-5-pro", "gpt-5-pro-2025-10-06", "openai/gpt-5-pro-2025-10-06"], Reasoning::CHOICES_HIGH_ONLY),
            (&medium_high, Reasoning::CHOICES_MEDIUM_HIGH),
            (&none, &[]),
        ];
        for (models, expected) in cases {
            for model in *models {
                assert_eq!(p.model_thinking_choices(model), *expected, "{model:?}");
            }
        }
        assert!(no_off.iter().all(|m| !p.model_thinking_choices(m).contains(&Reasoning::Off)));

        p.kind = ApiKind::AnthropicMessages;
        for model in ["claude-sonnet-4-5", "claude-sonnet-5.6", "anthropic/claude-sonnet-5.6"] {
            assert!(p.model_thinking_choices(model).is_empty(), "{model}");
            assert_eq!(p.effective_reasoning(model), None, "{model}");
        }

        for cli in SUBSCRIPTIONS {
            let cli_p = Provider::from_cli(cli);
            assert!(cli_p.model_thinking_choices("default").is_empty(), "{:?}", cli.kind);
            assert_eq!(cli_p.effective_reasoning("default"), None, "{:?}", cli.kind);
        }
    }

    #[test]
    fn effective_reasoning_clamps_unsupported_levels() {
        let mut p = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
        let cases = [
            ("gpt-5.5", Reasoning::Auto, Some(Reasoning::Auto)),
            ("gpt-5.5", Reasoning::High, Some(Reasoning::High)),
            ("deepseek-flash", Reasoning::High, Some(Reasoning::High)),
            ("deepseek-flash", Reasoning::Medium, Some(Reasoning::Auto)),
            ("deepseek-v4.1-flash", Reasoning::Medium, Some(Reasoning::Auto)),
            ("gpt-6.1-sol", Reasoning::High, Some(Reasoning::High)),
            ("gpt-oss:20b", Reasoning::High, Some(Reasoning::High)),
            ("gpt-5-pro", Reasoning::High, Some(Reasoning::High)),
            ("gpt-5.2-pro", Reasoning::High, Some(Reasoning::High)),
            ("gpt-5.4-pro", Reasoning::High, Some(Reasoning::High)),
            ("gpt-5.5-pro", Reasoning::High, Some(Reasoning::High)),
            ("gpt-4.1", Reasoning::High, None),
            ("gpt-5-pro", Reasoning::Low, Some(Reasoning::Auto)),
            ("gpt-5.2-pro", Reasoning::Low, Some(Reasoning::Auto)),
            ("gpt-5.4-pro", Reasoning::Low, Some(Reasoning::Auto)),
            ("gpt-5.5-pro", Reasoning::Low, Some(Reasoning::Auto)),
            ("gpt-5-pro", Reasoning::Medium, Some(Reasoning::Auto)),
            ("gpt-5.2-pro", Reasoning::Medium, Some(Reasoning::Medium)),
            ("gpt-5.4-pro", Reasoning::Medium, Some(Reasoning::Medium)),
            ("gpt-5.5-pro", Reasoning::Medium, Some(Reasoning::Medium)),
            ("gpt-6-sol", Reasoning::Off, Some(Reasoning::Off)),
            ("deepseek-flash", Reasoning::Off, Some(Reasoning::Off)),
            ("gemini-2.5-flash", Reasoning::Off, Some(Reasoning::Off)),
            ("gpt-6.2-astra", Reasoning::Off, Some(Reasoning::Auto)),
            ("gpt-6.1-sol", Reasoning::Off, Some(Reasoning::Auto)),
            ("gpt-oss:20b", Reasoning::Off, Some(Reasoning::Auto)),
            ("gpt-5.4-pro", Reasoning::Off, Some(Reasoning::Auto)),
            ("gpt-5.5-pro", Reasoning::Off, Some(Reasoning::Auto)),
            ("gemini-3-pro", Reasoning::Off, Some(Reasoning::Auto)),
            ("gemini-2.5-pro", Reasoning::Off, Some(Reasoning::Auto)),
            ("anthropic/claude-sonnet-5.6", Reasoning::High, Some(Reasoning::High)),
            ("anthropic/claude-sonnet-5.6", Reasoning::Off, Some(Reasoning::Auto)),
            ("anthropic/claude-opus-5.6", Reasoning::Off, Some(Reasoning::Auto)),
            ("anthropic/claude-sonnet-4.6", Reasoning::Off, Some(Reasoning::Off)),
            ("anthropic/claude-haiku-5.5", Reasoning::Off, Some(Reasoning::Off)),
            ("anthropic/claude-sonnet-4.5", Reasoning::High, None),
            ("qwen/qwen3-coder", Reasoning::High, None),
            ("qwen/qwen3.8-max-prime", Reasoning::Off, Some(Reasoning::Auto)),
            ("openai/gpt-oss-safeguard-20b", Reasoning::High, None),
            ("openai/gpt-6.2-cyber", Reasoning::High, None),
        ];
        for (model, reasoning, expected) in cases {
            p.reasoning = reasoning;
            assert_eq!(p.effective_reasoning(model), expected, "{model} with {reasoning:?}");
        }
    }

    #[test]
    fn direct_openai_enforces_none_only_and_responses_only_models() {
        let Some(preset) = PRESETS.iter().find(|p| p.name == "OpenAI") else {
            assert!(PRESETS.iter().any(|p| p.name == "OpenAI"), "OpenAI preset missing");
            return;
        };
        let off_only = [
            "gpt-5.4",
            "gpt-5.4-2026-03-05",
            "gpt-5.4-mini",
            "gpt-5.4-nano",
            "gpt-5.5",
            "gpt-6-sol",
            "gpt-6-sol-2026-08-01",
            "gpt-6-luna",
            "gpt-6-luna-2026-08-01",
        ];
        let responses_or_unsupported = [
            "gpt-6.1-terra",
            "gpt-6.1-terra-2026-09-01",
            "gpt-6.1-sol",
            "gpt-6.2-sol",
            "gpt-6-astra",
            "gpt-6.2-astra",
            "gpt-6.3-astra",
            "gpt-6.2-cyber",
            "gpt-5-pro",
            "gpt-5.2-pro",
            "gpt-5.4-pro",
            "gpt-5.5-pro",
            "gpt-5-codex",
            "gpt-5.1-codex",
            "gpt-5.2-codex",
            "gpt-5.3-codex",
            "o1-pro",
            "o3-pro",
            "o3-deep-research",
            "o4-mini-deep-research",
            "gpt-5-search-api",
        ];
        for base_url in [preset.base_url, "https://us.api.openai.com/v1", "https://eu.api.openai.com/v1"] {
            let mut p = Provider::new("OpenAI", ApiKind::OpenAiCompletions, base_url);
            for model in off_only {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES_OFF_ONLY, "{base_url} {model}");
                p.reasoning = Reasoning::Off;
                assert_eq!(p.effective_reasoning(model), Some(Reasoning::Off), "{base_url} {model} Off");
                for level in [Reasoning::Low, Reasoning::Medium, Reasoning::High] {
                    p.reasoning = level;
                    assert_eq!(p.effective_reasoning(model), Some(Reasoning::Auto), "{base_url} {model} {level:?}");
                }
            }
            for model in responses_or_unsupported {
                assert!(p.model_thinking_choices(model).is_empty(), "{base_url} {model}");
                for level in Reasoning::CHOICES {
                    p.reasoning = *level;
                    assert_eq!(p.effective_reasoning(model), None, "{base_url} {model} {level:?}");
                }
            }
            for model in ["gpt-5.1", "gpt-5.2", "gpt-5.3"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES, "{base_url} {model}");
            }
            for model in ["gpt-5", "gpt-5-mini", "gpt-5-nano", "o1", "o3", "o3-mini", "o4-mini"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES_NO_OFF, "{base_url} {model}");
            }
        }
        // Non-direct hosts (including lookalike subdomains/prefixes) stay on gateway heuristics.
        for base_url in
            ["https://openrouter.ai/api/v1", "https://api.openai.com.evil.test/v1", "https://fakeapi.openai.com/v1", "http://127.0.0.1:8080/v1"]
        {
            let p = Provider::new("Gateway", ApiKind::OpenAiCompletions, base_url);
            for model in ["gpt-5.5", "gpt-6.1-terra"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES, "{base_url} {model}");
            }
            for model in ["gpt-6.2-sol", "gpt-6.3-astra"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES_NO_OFF, "{base_url} {model}");
            }
        }
    }

    #[test]
    fn direct_deepseek_restricts_efforts_to_tool_safe_none() {
        let preset = PRESETS.iter().find(|p| p.name == "DeepSeek");
        assert!(preset.is_some(), "DeepSeek preset missing");
        let Some(preset) = preset else { return };
        for base_url in [preset.base_url, "https://cn.api.deepseek.com/v1"] {
            let mut p = Provider::new("DeepSeek", ApiKind::OpenAiCompletions, base_url);
            for model in ["deepseek-flash", "deepseek-v4-pro", "deepseek-v3.2"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES_OFF_ONLY, "{base_url} {model}");
                p.reasoning = Reasoning::Off;
                assert_eq!(p.effective_reasoning(model), Some(Reasoning::Off), "{base_url} {model} Off");
                for level in [Reasoning::Low, Reasoning::Medium, Reasoning::High] {
                    p.reasoning = level;
                    assert_eq!(p.effective_reasoning(model), Some(Reasoning::Auto), "{base_url} {model} {level:?}");
                }
            }
            for model in ["deepseek-reasoner", "deepseek-r1", "deepseek-chat"] {
                assert!(p.model_thinking_choices(model).is_empty(), "{base_url} {model}");
                assert_eq!(p.effective_reasoning(model), None, "{base_url} {model}");
            }
            // Stale persisted catalog entries on direct DeepSeek are clamped too.
            p.model_efforts.insert("deepseek-flash".into(), vec![Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]);
            p.model_efforts.insert("deepseek-custom-thinking".into(), vec![Reasoning::Auto, Reasoning::Low, Reasoning::High]);
            assert_eq!(p.model_thinking_choices("deepseek-flash"), Reasoning::CHOICES_OFF_ONLY, "{base_url} stale flash");
            assert!(p.model_thinking_choices("deepseek-custom-thinking").is_empty(), "{base_url} stale mandatory");
        }
        // Non-direct and lookalike hosts keep gateway heuristics.
        for base_url in ["https://openrouter.ai/api/v1", "https://fakeapi.deepseek.com/v1", "https://api.deepseek.com.evil.test/v1"] {
            let p = Provider::new("Gateway", ApiKind::OpenAiCompletions, base_url);
            for model in ["deepseek-flash", "deepseek-v4-pro"] {
                assert_eq!(p.model_thinking_choices(model), Reasoning::CHOICES_NO_MEDIUM, "{base_url} {model}");
            }
            assert_eq!(p.model_thinking_choices("deepseek-reasoner"), Reasoning::CHOICES_NO_OFF, "{base_url} reasoner");
            assert_eq!(p.model_thinking_choices("deepseek-v3.2"), Reasoning::CHOICES, "{base_url} v3.2");
        }
    }

    #[test]
    fn model_efforts_override_static_heuristics_and_persist() {
        let dir = std::env::temp_dir().join(format!("figcraft-agent-efforts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("agents.json");

        let mut p = Provider::new("OpenRouter", ApiKind::OpenAiCompletions, "https://openrouter.ai/api/v1");
        p.model_efforts.insert("deepseek/deepseek-v4.1-flash".into(), vec![Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]);
        p.model_efforts.insert("qwen/qwen3-32b".into(), Vec::new());

        assert_eq!(p.model_thinking_choices("deepseek/deepseek-v4.1-flash"), &[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]);
        p.reasoning = Reasoning::Medium;
        assert_eq!(p.effective_reasoning("deepseek/deepseek-v4.1-flash"), Some(Reasoning::Auto));
        p.reasoning = Reasoning::Low;
        assert_eq!(p.effective_reasoning("deepseek/deepseek-v4.1-flash"), Some(Reasoning::Low));
        assert!(p.model_thinking_choices("qwen/qwen3-32b").is_empty());
        assert_eq!(p.effective_reasoning("qwen/qwen3-32b"), None);

        let mut f = AgentsFile::default();
        f.providers.push(p);
        f.providers.push(Provider::new("Plain", ApiKind::OpenAiCompletions, "https://example.test/v1"));
        f.save(Some(&path)).expect("saved");
        let raw = std::fs::read_to_string(&path).expect("read");
        assert!(raw.contains("\"modelEfforts\""), "non-empty modelEfforts should serialize");
        assert_eq!(raw.matches("\"modelEfforts\"").count(), 1, "empty modelEfforts should be skipped");

        let (back, err) = AgentsFile::load(Some(&path));
        assert!(err.is_none());
        assert_eq!(
            back.providers[0].model_thinking_choices("deepseek/deepseek-v4.1-flash"),
            &[Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]
        );
        assert!(back.providers[0].model_thinking_choices("qwen/qwen3-32b").is_empty());
        assert!(back.providers[1].model_efforts.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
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
