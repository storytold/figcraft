//! Local MCP harness configuration for LLM coding agents (`Antigravity`, `Claude Code`,
//! `Claude Desktop`, `Codex`).
//!
//! Reads, inspects, and updates each harness's local configuration file so `figcraft-cli mcp
//! --attach <port>` (or headless `figcraft-cli mcp`) is registered under `figcraft`.
//! Because these files live in the user's home/config directories (`~/.gemini/antigravity/…`,
//! `~/.claude.json`, `~/.codex/config.toml`), file operations here use `#[allow(clippy::disallowed_methods)]`
//! just like preferences and installed plugins.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Supported LLM harnesses that speak the Model Context Protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HarnessKind {
    Antigravity,
    ClaudeCode,
    ClaudeDesktop,
    Codex,
}

impl HarnessKind {
    pub const ALL: [HarnessKind; 4] = [HarnessKind::Antigravity, HarnessKind::ClaudeCode, HarnessKind::ClaudeDesktop, HarnessKind::Codex];

    /// Machine-readable identifier used in CLI flags and status output.
    pub fn id(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::ClaudeCode => "claude-code",
            Self::ClaudeDesktop => "claude-desktop",
            Self::Codex => "codex",
        }
    }

    /// Human-readable display name shown in the UI and CLI output.
    pub fn label(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::ClaudeCode => "Claude Code",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::Codex => "Codex",
        }
    }

    /// Parse a harness identifier or alias (`antigravity`, `claude-code`, `claude-desktop`, `codex`).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "antigravity" | "agy" => Some(Self::Antigravity),
            "claude" | "claude-code" | "claudecode" => Some(Self::ClaudeCode),
            "claude-desktop" | "claudedesktop" => Some(Self::ClaudeDesktop),
            "codex" | "openai-codex" => Some(Self::Codex),
            _ => None,
        }
    }
}

/// Inspection status of a single LLM harness on this machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessStatus {
    pub id: String,
    pub label: String,
    pub config_path: PathBuf,
    pub configured: bool,
    pub attached_port: Option<u16>,
    pub snippet: String,
}

/// Home directory for the current user.
fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Default configuration file path for `kind` on `os` (`"macos"`, `"windows"`, `"linux"`, etc.)
/// given `home` and optional platform environment overrides (`APPDATA`, `XDG_CONFIG_HOME`,
/// `CODEX_HOME`).
pub fn config_path_for_os(
    kind: HarnessKind,
    os: &str,
    home: &Path,
    appdata: Option<&Path>,
    xdg_config: Option<&Path>,
    codex_home: Option<&Path>,
) -> PathBuf {
    match kind {
        HarnessKind::Antigravity => home.join(".gemini").join("antigravity").join("mcp_config.json"),
        HarnessKind::ClaudeCode => home.join(".claude.json"),
        HarnessKind::ClaudeDesktop => match os {
            "macos" => home.join("Library").join("Application Support").join("Claude").join("claude_desktop_config.json"),
            "windows" => appdata
                .map(Path::to_path_buf)
                .unwrap_or_else(|| home.join("AppData").join("Roaming"))
                .join("Claude")
                .join("claude_desktop_config.json"),
            _ => xdg_config.map(Path::to_path_buf).unwrap_or_else(|| home.join(".config")).join("Claude").join("claude_desktop_config.json"),
        },
        HarnessKind::Codex => codex_home.map(Path::to_path_buf).unwrap_or_else(|| home.join(".codex")).join("config.toml"),
    }
}

/// Default configuration file path for `kind` under `home`.
pub fn config_path_in(kind: HarnessKind, home: &Path) -> PathBuf {
    config_path_for_os(kind, std::env::consts::OS, home, None, None, None)
}

/// Read a non-empty environment variable as a `PathBuf`.
fn non_empty_env_path(var: &str) -> Option<PathBuf> {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Default configuration file path for `kind` on this system.
pub fn config_path(kind: HarnessKind) -> Option<PathBuf> {
    let home = home_dir()?;
    let appdata = non_empty_env_path("APPDATA");
    let xdg_config = non_empty_env_path("XDG_CONFIG_HOME");
    let codex_home = non_empty_env_path("CODEX_HOME");
    Some(config_path_for_os(kind, std::env::consts::OS, &home, appdata.as_deref(), xdg_config.as_deref(), codex_home.as_deref()))
}

/// Locate the `figcraft-cli` binary to invoke from MCP harness configs.
/// Checks `FIGCRAFT_CLI` first, then the current executable and its sibling directory, Linux
/// `APPIMAGE`, `~/.cargo/bin`, and falls back to `"figcraft-cli"` (or `"figcraft-cli.exe"` on
/// Windows) on `PATH`.
#[allow(clippy::disallowed_methods)]
pub fn detect_cli_binary() -> String {
    let bin_name = if cfg!(windows) { "figcraft-cli.exe" } else { "figcraft-cli" };
    if let Some(explicit) = non_empty_env_path("FIGCRAFT_CLI")
        && explicit.is_file()
    {
        return explicit.to_string_lossy().into_owned();
    }
    if let Ok(exe) = std::env::current_exe() {
        if exe.file_name().and_then(|n| n.to_str()) == Some(bin_name) && exe.is_file() {
            return exe.to_string_lossy().into_owned();
        }
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return sibling.to_string_lossy().into_owned();
            }
        }
    }
    if let Some(appimage) = non_empty_env_path("APPIMAGE")
        && appimage.is_file()
    {
        return appimage.to_string_lossy().into_owned();
    }
    if let Some(home) = home_dir() {
        let cargo_bin = home.join(".cargo").join("bin").join(bin_name);
        if cargo_bin.is_file() {
            return cargo_bin.to_string_lossy().into_owned();
        }
    }
    bin_name.to_string()
}

/// Whether `cli_bin` is a Linux `.AppImage` bundle (which runs the CLI via `<AppImage> cli ...`).
pub fn is_appimage(cli_bin: &str) -> bool {
    cli_bin.trim().to_ascii_lowercase().ends_with(".appimage")
}

/// Build the args array for `figcraft-cli mcp` (`Some(port)` attaches to the running desktop app;
/// `None` runs a standalone headless MCP session).
pub fn mcp_args(port: Option<u16>) -> Vec<String> {
    match port {
        Some(p) => vec!["mcp".into(), "--attach".into(), p.to_string()],
        None => vec!["mcp".into()],
    }
}

/// Build the args array for `cli_bin` (`FigCraft.AppImage` takes a leading `"cli"` subcommand).
pub fn mcp_args_for(cli_bin: &str, port: Option<u16>) -> Vec<String> {
    let mut args = if is_appimage(cli_bin) { vec!["cli".to_string()] } else { Vec::new() };
    args.extend(mcp_args(port));
    args
}

/// Format a copy-ready command line for attaching `cli_bin` to `port`, quoting paths with spaces.
pub fn attach_command(cli_bin: &str, port: u16) -> String {
    let args = mcp_args_for(cli_bin, Some(port)).join(" ");
    if cli_bin.contains(' ') { format!("\"{cli_bin}\" {args}") } else { format!("{cli_bin} {args}") }
}

/// Ready-to-copy configuration snippet for `kind`.
pub fn snippet(kind: HarnessKind, cli_bin: &str, port: Option<u16>) -> String {
    let args = mcp_args_for(cli_bin, port);
    match kind {
        HarnessKind::Antigravity | HarnessKind::ClaudeCode | HarnessKind::ClaudeDesktop => {
            let doc = json!({
                "mcpServers": {
                    "figcraft": {
                        "command": cli_bin,
                        "args": args,
                    }
                }
            });
            serde_json::to_string_pretty(&doc).unwrap_or_default()
        }
        HarnessKind::Codex => {
            let quoted_args: Vec<String> = args.iter().map(|a| format!("{a:?}")).collect();
            format!("[mcp_servers.figcraft]\ncommand = {:?}\nargs = [{}]\n", cli_bin, quoted_args.join(", "))
        }
    }
}

/// Inspect a single harness's configuration at `path`.
#[allow(clippy::disallowed_methods)]
pub fn inspect_at(kind: HarnessKind, path: &Path, cli_bin: &str, port: Option<u16>) -> HarnessStatus {
    let snip = snippet(kind, cli_bin, port);
    let content = std::fs::read_to_string(path).ok();
    let (configured, attached_port) = match (kind, content.as_deref()) {
        (HarnessKind::Antigravity | HarnessKind::ClaudeCode | HarnessKind::ClaudeDesktop, Some(text)) => inspect_json(text),
        (HarnessKind::Codex, Some(text)) => inspect_codex_toml(text),
        (_, None) => (false, None),
    };
    HarnessStatus {
        id: kind.id().to_string(),
        label: kind.label().to_string(),
        config_path: path.to_path_buf(),
        configured,
        attached_port,
        snippet: snip,
    }
}

/// Inspect a JSON MCP config (`mcpServers.figcraft`) and return `(configured, attached_port)`.
fn inspect_json(text: &str) -> (bool, Option<u16>) {
    let Ok(val) = serde_json::from_str::<Value>(text) else {
        return (false, None);
    };
    let Some(entry) = val.get("mcpServers").and_then(|s| s.get("figcraft")) else {
        return (false, None);
    };
    let has_cmd = entry.get("command").and_then(Value::as_str).is_some_and(|c| !c.is_empty());
    let args: Vec<&str> = entry.get("args").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    (has_cmd, attached_port(&args))
}

/// Inspect a Codex TOML config (`[mcp_servers.figcraft]`) and return `(configured, attached_port)`.
fn inspect_codex_toml(text: &str) -> (bool, Option<u16>) {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        return (false, None);
    };
    let Some(entry) = doc.get("mcp_servers").and_then(|s| s.get("figcraft")) else {
        return (false, None);
    };
    // Codex skips an entry with `enabled = false`, so that one isn't configured.
    let enabled = entry.get("enabled").and_then(toml_edit::Item::as_bool) != Some(false);
    let has_cmd = enabled && entry.get("command").and_then(toml_edit::Item::as_str).is_some_and(|c| !c.is_empty());
    let args: Vec<&str> =
        entry.get("args").and_then(toml_edit::Item::as_array).map(|a| a.iter().filter_map(toml_edit::Value::as_str).collect()).unwrap_or_default();
    (has_cmd, attached_port(&args))
}

/// The port in `--attach <port>` or `--attach=<port>` among `args` (the last one wins).
fn attached_port(args: &[&str]) -> Option<u16> {
    let mut port = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if *arg == "--attach"
            && let Some(p) = iter.next().and_then(|v| v.parse::<u16>().ok())
        {
            port = Some(p);
        } else if let Some(p) = arg.strip_prefix("--attach=").and_then(|v| v.parse::<u16>().ok()) {
            port = Some(p);
        }
    }
    port
}

/// Inspect all supported harnesses using the current user's platform config paths.
pub fn inspect_all(cli_bin: &str, port: Option<u16>) -> Vec<HarnessStatus> {
    HarnessKind::ALL.into_iter().filter_map(|k| config_path(k).map(|p| inspect_at(k, &p, cli_bin, port))).collect()
}

/// Resolve symlinks (including relative and dangling symlinks) so atomic replacement updates the
/// underlying target file instead of replacing the symlink itself.
#[allow(clippy::disallowed_methods)]
fn resolve_install_target(path: &Path) -> Result<PathBuf, String> {
    let mut cur = path.to_path_buf();
    for _ in 0..32 {
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link = std::fs::read_link(&cur).map_err(|e| format!("couldn't read symlink {}: {e}", cur.display()))?;
                cur = if link.is_absolute() {
                    link
                } else if let Some(parent) = cur.parent() {
                    parent.join(link)
                } else {
                    link
                };
            }
            _ => return Ok(cur),
        }
    }
    Err(format!("too many symlink levels resolving {}", path.display()))
}

/// Install or update the `figcraft` MCP server entry in `path` for `kind`, preserving all other
/// settings in the file, existing file permissions, and symlinks, writing atomically via a temporary
/// file rename.
#[allow(clippy::disallowed_methods)]
pub fn install_at(kind: HarnessKind, path: &Path, cli_bin: &str, port: Option<u16>) -> Result<HarnessStatus, String> {
    let target = resolve_install_target(path)?;
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("couldn't create {}: {e}", parent.display()))?;
    }
    let existing_perms = match std::fs::metadata(&target) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("couldn't stat {}: {e}", target.display())),
    };
    let existing = if existing_perms.is_some() {
        Some(std::fs::read_to_string(&target).map_err(|e| format!("couldn't read {}: {e}", target.display()))?)
    } else {
        None
    };
    let updated = match kind {
        HarnessKind::Antigravity | HarnessKind::ClaudeCode | HarnessKind::ClaudeDesktop => merge_json_config(existing.as_deref(), cli_bin, port)?,
        HarnessKind::Codex => merge_codex_toml(existing.as_deref(), cli_bin, port)?,
    };
    static NEXT_TMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT_TMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = target.with_extension(format!("figcraft-{}-{seq}.tmp", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(&tmp)
        .and_then(|mut f| {
            use std::io::Write;
            f.write_all(updated.as_bytes())
        })
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("couldn't write {}: {e}", target.display())
        })?;
    if let Some(perms) = existing_perms {
        std::fs::set_permissions(&tmp, perms).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("couldn't set permissions on {}: {e}", target.display())
        })?;
    }
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("couldn't write {}: {e}", target.display())
    })?;
    Ok(inspect_at(kind, path, cli_bin, port))
}

/// Install or update the `figcraft` MCP server entry in `kind`'s default config path.
pub fn install(kind: HarnessKind, cli_bin: &str, port: Option<u16>) -> Result<HarnessStatus, String> {
    let path = config_path(kind).ok_or_else(|| "couldn't determine your home directory".to_string())?;
    install_at(kind, &path, cli_bin, port)
}

/// Merge `figcraft` into a JSON `mcpServers` object while preserving all other keys, including the
/// existing `figcraft` entry's own settings other than `command` and `args`. An HTTP transport on
/// the entry (`url`, `serverUrl`, `headers`, `type`) is replaced by the stdio one.
fn merge_json_config(existing: Option<&str>, cli_bin: &str, port: Option<u16>) -> Result<String, String> {
    let mut root = match existing {
        Some(s) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).map_err(|e| format!("existing config is not valid JSON: {e}"))?,
        _ => json!({}),
    };
    let obj = root.as_object_mut().ok_or_else(|| "existing config root is not a JSON object".to_string())?;
    let servers = obj.entry("mcpServers").or_insert_with(|| json!({}));
    let servers_obj = servers.as_object_mut().ok_or_else(|| "`mcpServers` in config is not a JSON object".to_string())?;
    // Only `command` and `args` change: the entry's other settings (`env`, …) may be needed to launch the CLI.
    let entry = servers_obj.entry("figcraft").or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(entry) = entry.as_object_mut() {
        // An HTTP/SSE transport on the entry would conflict with the stdio bridge, so it is replaced.
        for key in ["url", "serverUrl", "headers"] {
            entry.remove(key);
        }
        if entry.contains_key("type") {
            entry.insert("type".to_string(), json!("stdio"));
        }
        entry.insert("command".to_string(), json!(cli_bin));
        entry.insert("args".to_string(), json!(mcp_args_for(cli_bin, port)));
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

/// Set `command` and `args` of `[mcp_servers.figcraft]` in a Codex TOML configuration, keeping
/// everything else as written: other tables, comments, and the entry's own other settings (`env`,
/// timeouts…). An entry switched off with `enabled = false` is switched on, since Codex skips it,
/// and an HTTP transport on the entry is replaced by the stdio one. A config that isn't valid TOML
/// is refused, not overwritten.
fn merge_codex_toml(existing: Option<&str>, cli_bin: &str, port: Option<u16>) -> Result<String, String> {
    let mut doc = existing.unwrap_or_default().parse::<toml_edit::DocumentMut>().map_err(|e| format!("existing config is not valid TOML: {e}"))?;
    let servers = doc
        .entry("mcp_servers")
        .or_insert_with(|| {
            let mut t = toml_edit::Table::new();
            t.set_implicit(true);
            toml_edit::Item::Table(t)
        })
        .as_table_like_mut()
        .ok_or_else(|| "`mcp_servers` in config is not a table".to_string())?;
    let entry = servers
        .entry("figcraft")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| "`mcp_servers.figcraft` in config is not a table".to_string())?;
    // Codex refuses an entry with both transports, so an HTTP one (`url` and its settings) is replaced.
    for key in ["url", "bearer_token_env_var", "http_headers", "env_http_headers"] {
        entry.remove(key);
    }
    if entry.contains_key("enabled") {
        entry.insert("enabled", toml_edit::value(true));
    }
    entry.insert("command", toml_edit::value(cli_bin));
    entry.insert("args", toml_edit::value(mcp_args_for(cli_bin, port).into_iter().collect::<toml_edit::Array>()));
    Ok(doc.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_json_preserving_other_servers_and_keys() {
        let existing = r#"{
  "theme": "dark",
  "mcpServers": {
    "other": {
      "command": "npx",
      "args": ["-y", "other-mcp"]
    }
  }
}"#;
        let merged = merge_json_config(Some(existing), "/usr/local/bin/figcraft-cli", Some(47800)).unwrap();
        let val: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(val["theme"], "dark");
        assert_eq!(val["mcpServers"]["other"]["command"], "npx");
        assert_eq!(val["mcpServers"]["figcraft"]["command"], "/usr/local/bin/figcraft-cli");
        assert_eq!(val["mcpServers"]["figcraft"]["args"], json!(["mcp", "--attach", "47800"]));
        let (ok, port) = inspect_json(&merged);
        assert!(ok);
        assert_eq!(port, Some(47800));
    }

    #[test]
    fn merges_json_keeping_the_figcraft_entry_settings() {
        let existing = r#"{"mcpServers":{"figcraft":{"command":"old","args":["x"],"env":{"PATH":"/opt/bin"},"type":"stdio"}}}"#;
        let merged = merge_json_config(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        let val: Value = serde_json::from_str(&merged).unwrap();
        let entry = &val["mcpServers"]["figcraft"];
        assert_eq!(entry["command"], "/bin/figcraft-cli");
        assert_eq!(entry["args"], json!(["mcp", "--attach", "47800"]));
        assert_eq!(entry["env"]["PATH"], "/opt/bin");
        assert_eq!(entry["type"], "stdio");
    }

    #[test]
    fn merges_json_replacing_an_http_figcraft_entry() {
        let existing = r#"{"mcpServers":{"figcraft":{"type":"http","url":"http://127.0.0.1:9/mcp","serverUrl":"http://127.0.0.1:9/mcp","headers":{"X":"1"},"env":{"A":"b"}}}}"#;
        let merged = merge_json_config(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        let val: Value = serde_json::from_str(&merged).unwrap();
        let entry = val["mcpServers"]["figcraft"].as_object().unwrap();
        assert_eq!(entry["type"], "stdio");
        assert_eq!(entry["command"], "/bin/figcraft-cli");
        assert_eq!(entry["env"]["A"], "b");
        for key in ["url", "serverUrl", "headers"] {
            assert!(!entry.contains_key(key), "{key} is removed");
        }
    }

    #[test]
    fn merges_codex_toml_preserving_existing_sections() {
        let existing = r#"model = "o3"

[mcp_servers.other]
command = "other"
args = ["serve"]
"#;
        let merged = merge_codex_toml(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        assert!(merged.contains("model = \"o3\""));
        assert!(merged.contains("[mcp_servers.other]"));
        assert!(merged.contains("[mcp_servers.figcraft]"));
        let (ok, port) = inspect_codex_toml(&merged);
        assert!(ok);
        assert_eq!(port, Some(47800));

        // Updating again replaces the section in place without duplicating it.
        let updated = merge_codex_toml(Some(&merged), "/bin/figcraft-cli", Some(47999)).unwrap();
        assert_eq!(updated.matches("[mcp_servers.figcraft]").count(), 1);
        let (ok2, port2) = inspect_codex_toml(&updated);
        assert!(ok2);
        assert_eq!(port2, Some(47999));
    }

    #[test]
    fn updating_codex_entry_keeps_its_other_settings_and_neighbours() {
        let existing = r#"# my config
[mcp_servers.figcraft] # added by FigCraft
command = "/old/figcraft-cli"
args = ["mcp", "--attach", "1"]
enabled = false
startup_timeout_sec = 30

[mcp_servers.figcraft.env]
TOKEN = "x"

[mcp_servers.other] # keep me
command = "other"
"#;
        let merged = merge_codex_toml(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        let doc: toml_edit::DocumentMut = merged.parse().unwrap();
        let fig = &doc["mcp_servers"]["figcraft"];
        assert_eq!(fig["command"].as_str(), Some("/bin/figcraft-cli"));
        assert_eq!(fig["enabled"].as_bool(), Some(true), "Codex skips a disabled entry, so configuring switches it on");
        assert_eq!(fig["startup_timeout_sec"].as_integer(), Some(30));
        assert_eq!(fig["env"]["TOKEN"].as_str(), Some("x"));
        assert_eq!(doc["mcp_servers"]["other"]["command"].as_str(), Some("other"));
        assert!(merged.contains("# my config") && merged.contains("# keep me"));
        assert_eq!(inspect_codex_toml(&merged), (true, Some(47800)));
        assert!(!inspect_codex_toml(existing).0, "a disabled entry isn't reported as configured");

        // A quoted header names the same table: it's updated, not duplicated.
        let quoted = merge_codex_toml(Some("[mcp_servers.\"figcraft\"]\ncommand = \"x\"\n"), "/bin/figcraft-cli", Some(1)).unwrap();
        assert_eq!(quoted.parse::<toml_edit::DocumentMut>().unwrap()["mcp_servers"]["figcraft"]["command"].as_str(), Some("/bin/figcraft-cli"));

        // An HTTP transport is replaced: Codex refuses `url` next to `command`.
        let http = "[mcp_servers.figcraft]
url = \"http://x/mcp\"
bearer_token_env_var = \"T\"
tool_timeout_sec = 5
";
        let stdio = merge_codex_toml(Some(http), "/bin/figcraft-cli", Some(1)).unwrap().parse::<toml_edit::DocumentMut>().unwrap();
        let fig = &stdio["mcp_servers"]["figcraft"];
        assert!(fig.get("url").is_none() && fig.get("bearer_token_env_var").is_none());
        assert_eq!(fig["tool_timeout_sec"].as_integer(), Some(5));

        // Invalid TOML is refused rather than overwritten.
        assert!(merge_codex_toml(Some("[mcp_servers.figcraft\n"), "/bin/figcraft-cli", Some(1)).is_err());
    }

    #[test]
    fn resolves_config_paths_across_macos_linux_and_windows() {
        let home = Path::new("/home/alice");
        assert_eq!(
            config_path_for_os(HarnessKind::Antigravity, "linux", home, None, None, None),
            PathBuf::from("/home/alice/.gemini/antigravity/mcp_config.json")
        );
        assert_eq!(config_path_for_os(HarnessKind::ClaudeCode, "linux", home, None, None, None), PathBuf::from("/home/alice/.claude.json"));
        assert_eq!(
            config_path_for_os(HarnessKind::ClaudeDesktop, "linux", home, None, None, None),
            PathBuf::from("/home/alice/.config/Claude/claude_desktop_config.json")
        );
        assert_eq!(
            config_path_for_os(HarnessKind::ClaudeDesktop, "linux", home, None, Some(Path::new("/custom/xdg")), None),
            PathBuf::from("/custom/xdg/Claude/claude_desktop_config.json")
        );
        assert_eq!(
            config_path_for_os(HarnessKind::ClaudeDesktop, "macos", home, None, None, None),
            PathBuf::from("/home/alice/Library/Application Support/Claude/claude_desktop_config.json")
        );
        assert_eq!(
            config_path_for_os(HarnessKind::ClaudeDesktop, "windows", home, None, None, None),
            PathBuf::from("/home/alice/AppData/Roaming/Claude/claude_desktop_config.json")
        );
        assert_eq!(
            config_path_for_os(HarnessKind::ClaudeDesktop, "windows", home, Some(Path::new("C:/Users/Alice/AppData/Roaming")), None, None),
            PathBuf::from("C:/Users/Alice/AppData/Roaming/Claude/claude_desktop_config.json")
        );
        assert_eq!(
            config_path_for_os(HarnessKind::Codex, "linux", home, None, None, Some(Path::new("/custom/codex"))),
            PathBuf::from("/custom/codex/config.toml")
        );
    }

    #[test]
    fn supports_linux_appimage_and_windows_backslash_paths() {
        let appimage = "/opt/FigCraft-x86_64.AppImage";
        assert!(is_appimage(appimage));
        assert_eq!(mcp_args_for(appimage, Some(47800)), vec!["cli", "mcp", "--attach", "47800"]);
        assert_eq!(attach_command(appimage, 47800), "/opt/FigCraft-x86_64.AppImage cli mcp --attach 47800");
        let linux_json = merge_json_config(None, appimage, Some(47800)).unwrap();
        let val: Value = serde_json::from_str(&linux_json).unwrap();
        assert_eq!(val["mcpServers"]["figcraft"]["args"], json!(["cli", "mcp", "--attach", "47800"]));
        assert_eq!(inspect_json(&linux_json), (true, Some(47800)));

        let win_bin = r"C:\Program Files\FigCraft\figcraft-cli.exe";
        assert_eq!(attach_command(win_bin, 47800), r#""C:\Program Files\FigCraft\figcraft-cli.exe" mcp --attach 47800"#);
        let win_json = merge_json_config(None, win_bin, Some(47800)).unwrap();
        let win_val: Value = serde_json::from_str(&win_json).unwrap();
        assert_eq!(win_val["mcpServers"]["figcraft"]["command"], win_bin);
        assert_eq!(inspect_json(&win_json), (true, Some(47800)));

        let win_toml = merge_codex_toml(None, win_bin, Some(47800)).unwrap();
        let win_doc: toml_edit::DocumentMut = win_toml.parse().unwrap();
        assert_eq!(win_doc["mcp_servers"]["figcraft"]["command"].as_str(), Some(win_bin));
        assert_eq!(inspect_codex_toml(&win_toml), (true, Some(47800)));
    }

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn install_at_replaces_an_existing_config() {
        let dir = std::env::temp_dir().join(format!("figcraft-harness-update-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let json_cfg = dir.join("claude.json");
        std::fs::write(&json_cfg, r#"{"theme":"dark","mcpServers":{"figcraft":{"command":"old","args":[]}}}"#).unwrap();
        assert!(install_at(HarnessKind::ClaudeCode, &json_cfg, "figcraft-cli", Some(47800)).unwrap().configured);
        assert!(install_at(HarnessKind::ClaudeCode, &json_cfg, "figcraft-cli", Some(47801)).unwrap().configured);
        let json_text = std::fs::read_to_string(&json_cfg).unwrap();
        let val: Value = serde_json::from_str(&json_text).unwrap();
        assert_eq!(val["theme"], "dark");
        assert_eq!(val["mcpServers"]["figcraft"]["command"], "figcraft-cli");
        assert_eq!(inspect_json(&json_text), (true, Some(47801)));

        let toml_cfg = dir.join("config.toml");
        std::fs::write(&toml_cfg, "model = \"x\"\n").unwrap();
        assert!(install_at(HarnessKind::Codex, &toml_cfg, "figcraft-cli", Some(47800)).unwrap().configured);
        assert!(install_at(HarnessKind::Codex, &toml_cfg, "figcraft-cli", Some(47801)).unwrap().configured);
        let toml_text = std::fs::read_to_string(&toml_cfg).unwrap();
        assert!(toml_text.contains("model = \"x\""));
        assert_eq!(inspect_codex_toml(&toml_text), (true, Some(47801)));

        let leftovers = std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "tmp")).count();
        assert_eq!(leftovers, 0, "no temporary files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn install_at_preserves_symlinks_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("figcraft-harness-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();

        let real_cfg = dir.join("dotfiles").join("claude.json");
        std::fs::write(&real_cfg, r#"{"theme":"dark"}"#).unwrap();
        std::fs::set_permissions(&real_cfg, std::fs::Permissions::from_mode(0o600)).unwrap();

        let link_cfg = dir.join(".claude.json");
        symlink("dotfiles/claude.json", &link_cfg).unwrap();

        let status = install_at(HarnessKind::ClaudeCode, &link_cfg, "/usr/local/bin/figcraft-cli", Some(47800)).unwrap();
        assert!(status.configured);
        assert!(std::fs::symlink_metadata(&link_cfg).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::metadata(&real_cfg).unwrap().permissions().mode() & 0o777, 0o600);

        // Also test a dangling relative symlink.
        let dangling_link = dir.join("dangling.json");
        let dangling_target = dir.join("dotfiles").join("new_mcp.json");
        symlink("dotfiles/new_mcp.json", &dangling_link).unwrap();
        let status2 = install_at(HarnessKind::Antigravity, &dangling_link, "/usr/local/bin/figcraft-cli", Some(47800)).unwrap();
        assert!(status2.configured);
        assert!(std::fs::symlink_metadata(&dangling_link).unwrap().file_type().is_symlink());
        assert!(dangling_target.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
