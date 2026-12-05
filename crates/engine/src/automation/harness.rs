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
    let mut attached_port = None;
    if let Some(args) = entry.get("args").and_then(Value::as_array) {
        let mut iter = args.iter().filter_map(Value::as_str);
        while let Some(arg) = iter.next() {
            if arg == "--attach"
                && let Some(p) = iter.next().and_then(|v| v.parse::<u16>().ok())
            {
                attached_port = Some(p);
            } else if let Some(rest) = arg.strip_prefix("--attach=")
                && let Ok(p) = rest.parse::<u16>()
            {
                attached_port = Some(p);
            }
        }
    }
    (has_cmd, attached_port)
}

/// Inspect a Codex TOML config (`[mcp_servers.figcraft]`) and return `(configured, attached_port)`.
fn inspect_codex_toml(text: &str) -> (bool, Option<u16>) {
    let mut in_section = false;
    let mut has_cmd = false;
    let mut attached_port = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if let Some(figcraft) = is_figcraft_table(line) {
            in_section = figcraft;
            continue;
        }
        if !in_section || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let v = v.trim();
            if k == "command" && v.len() >= 2 {
                has_cmd = true;
            } else if k == "args" {
                // Parse port after "--attach" if present.
                let tokens: Vec<&str> =
                    v.trim_start_matches('[').trim_end_matches(']').split(',').map(|t| t.trim().trim_matches('"').trim_matches('\'')).collect();
                for pair in tokens.windows(2) {
                    if pair[0] == "--attach"
                        && let Ok(p) = pair[1].parse::<u16>()
                    {
                        attached_port = Some(p);
                    }
                }
            }
        }
    }
    (has_cmd, attached_port)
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

/// Merge `figcraft` into a JSON `mcpServers` object while preserving all other keys.
fn merge_json_config(existing: Option<&str>, cli_bin: &str, port: Option<u16>) -> Result<String, String> {
    let mut root = match existing {
        Some(s) if !s.trim().is_empty() => serde_json::from_str::<Value>(s).map_err(|e| format!("existing config is not valid JSON: {e}"))?,
        _ => json!({}),
    };
    let obj = root.as_object_mut().ok_or_else(|| "existing config root is not a JSON object".to_string())?;
    let servers = obj.entry("mcpServers").or_insert_with(|| json!({}));
    let servers_obj = servers.as_object_mut().ok_or_else(|| "`mcpServers` in config is not a JSON object".to_string())?;
    // Only `command` and `args` are ours: keep the user's `env`, `cwd`, timeouts and the rest.
    let entry = servers_obj.entry("figcraft").or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(entry) = entry.as_object_mut() {
        entry.insert("command".to_string(), json!(cli_bin));
        entry.insert("args".to_string(), json!(mcp_args_for(cli_bin, port)));
    }
    let mut out = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    out.push('\n');
    Ok(out)
}

/// Merge `[mcp_servers.figcraft]` into a Codex TOML configuration while preserving other sections.
fn merge_codex_toml(existing: Option<&str>, cli_bin: &str, port: Option<u16>) -> Result<String, String> {
    let block = snippet(HarnessKind::Codex, cli_bin, port);
    let Some(text) = existing.filter(|s| !s.trim().is_empty()) else {
        return Ok(block);
    };
    let mut out_lines: Vec<&str> = Vec::new();
    let mut in_figcraft = false;
    let mut replaced = false;
    // The old `args = [...]` value being dropped, which may span several lines.
    let mut skipping: Option<TomlValueScan> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(scan) = skipping.as_mut() {
            scan.feed(line);
            if scan.done() {
                skipping = None;
            }
            continue;
        }
        if let Some(figcraft) = is_figcraft_table(trimmed) {
            if figcraft {
                in_figcraft = true;
                if !replaced {
                    for bl in block.trim_end().lines() {
                        out_lines.push(bl);
                    }
                    replaced = true;
                }
                continue;
            } else {
                in_figcraft = false;
            }
        }
        if in_figcraft {
            // Only `command` and `args` are ours: keep the user's `env`, `cwd`, timeouts and the rest.
            match trimmed.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("command", _)) => continue,
                Some(("args", value)) => {
                    let mut scan = TomlValueScan::default();
                    scan.feed(value);
                    skipping = (!scan.done()).then_some(scan);
                    continue;
                }
                _ => {}
            }
        }
        out_lines.push(line);
    }
    let mut result = out_lines.join("\n");
    if !result.ends_with('\n') {
        result.push('\n');
    }
    if !replaced {
        if !result.ends_with("\n\n") {
            result.push('\n');
        }
        result.push_str(&block);
    }
    if skipping.is_some() {
        // Writing now would drop the rest of the file along with the unfinished value.
        return Err("couldn't read the existing `args` in [mcp_servers.figcraft]; the config was left unchanged".to_string());
    }
    Ok(result)
}

/// For a TOML table header line, whether it opens `[mcp_servers.figcraft]`; `None` for any other
/// line. Headers may space their keys, quote them and end in a comment (`[ mcp_servers . "figcraft" ] # x`).
fn is_figcraft_table(line: &str) -> Option<bool> {
    let line = line.trim();
    let (array, mut rest) = match line.strip_prefix("[[") {
        Some(r) => (true, r),
        None => (false, line.strip_prefix('[')?),
    };
    let mut keys: Vec<String> = Vec::new();
    loop {
        rest = rest.trim_start();
        let key: String;
        if let Some(r) = rest.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = r.char_indices();
            let mut end = None;
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        end = Some(i + 1);
                        break;
                    }
                    // Escapes don't occur in our key; keeping the escaped character is enough to compare.
                    '\\' => out.extend(chars.next().map(|(_, e)| e)),
                    c => out.push(c),
                }
            }
            rest = r.get(end?..)?;
            key = out;
        } else if let Some(r) = rest.strip_prefix('\'') {
            let (k, after) = r.split_once('\'')?;
            key = k.to_string();
            rest = after;
        } else {
            let len = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len());
            if len == 0 {
                return None;
            }
            key = rest.get(..len)?.to_string();
            rest = rest.get(len..)?;
        }
        keys.push(key);
        rest = rest.trim_start();
        match rest.strip_prefix('.') {
            Some(r) => rest = r,
            None => break,
        }
    }
    let rest = rest.strip_prefix(if array { "]]" } else { "]" })?.trim_start();
    if !(rest.is_empty() || rest.starts_with('#')) {
        return None;
    }
    Some(!array && keys == ["mcp_servers", "figcraft"])
}

/// Follows one TOML value across lines: array brackets, ignoring those inside strings and comments.
#[derive(Default)]
struct TomlValueScan {
    depth: i32,
    /// The open string's delimiter: `"`, `'`, `"""` or `'''`.
    quote: Option<&'static str>,
}

impl TomlValueScan {
    fn feed(&mut self, line: &str) {
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            if let Some(q) = self.quote {
                if c == '\\' && q.starts_with('"') {
                    // Skip the escaped character with it.
                    let mut it = rest.chars();
                    it.next();
                    it.next();
                    rest = it.as_str();
                    continue;
                }
                if let Some(after) = rest.strip_prefix(q) {
                    self.quote = None;
                    rest = after;
                    continue;
                }
            } else {
                for q in ["\"\"\"", "'''", "\"", "'"] {
                    if rest.starts_with(q) {
                        self.quote = Some(q);
                        break;
                    }
                }
                if let Some(q) = self.quote {
                    rest = rest.get(q.len()..).unwrap_or("");
                    continue;
                }
                match c {
                    '#' => break,
                    '[' => self.depth += 1,
                    ']' => self.depth -= 1,
                    _ => {}
                }
            }
            rest = rest.get(c.len_utf8()..).unwrap_or("");
        }
        // A one-line string ends with its line; only triple-quoted strings run on.
        if matches!(self.quote, Some("\"") | Some("'")) {
            self.quote = None;
        }
    }

    fn done(&self) -> bool {
        self.depth <= 0 && self.quote.is_none()
    }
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
    fn merges_codex_toml_keeping_the_users_figcraft_settings() {
        let existing = r#"[mcp_servers.figcraft]
command = "/old/figcraft-cli"
args = [
  "mcp",
  "--attach",
  "1",
]
cwd = "/work"
startup_timeout_sec = 30

[mcp_servers.figcraft.env]
FOO = "bar"
"#;
        let merged = merge_codex_toml(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        assert!(merged.contains("cwd = \"/work\""), "{merged}");
        assert!(merged.contains("startup_timeout_sec = 30"), "{merged}");
        assert!(
            merged.contains(
                "[mcp_servers.figcraft.env]
FOO = \"bar\""
            ),
            "{merged}"
        );
        assert!(!merged.contains("/old/figcraft-cli"), "{merged}");
        assert!(!merged.contains("\"1\""), "{merged}");
        assert_eq!(merged.matches("command =").count(), 1, "{merged}");
        assert_eq!(merged.matches("args =").count(), 1, "{merged}");
        assert_eq!(inspect_codex_toml(&merged), (true, Some(47800)));
    }

    #[test]
    fn merges_codex_toml_ignoring_brackets_in_strings_and_comments() {
        let existing = r#"[mcp_servers.figcraft]
command = "/old"
args = ["a[b", 'c[[', "d\"[", # [ comment
  """e[
f[""",
]
cwd = "/work"

[mcp_servers.other]
command = "other"
"#;
        let merged = merge_codex_toml(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        assert!(merged.contains("cwd = \"/work\""), "{merged}");
        assert!(merged.contains("[mcp_servers.other]\ncommand = \"other\""), "{merged}");
        assert!(!merged.contains("a[b") && !merged.contains("f["), "{merged}");
        assert_eq!(inspect_codex_toml(&merged), (true, Some(47800)));

        // One-line values with brackets in strings end on their own line.
        let one_line = "[mcp_servers.figcraft]\nargs = [\"a[b\"]\ncwd = \"/w\"\n\n[x]\ny = 1\n";
        let merged = merge_codex_toml(Some(one_line), "/bin/figcraft-cli", None).unwrap();
        assert!(merged.contains("cwd = \"/w\"") && merged.contains("[x]\ny = 1"), "{merged}");

        // Valid header spellings are the same table: replaced in place, never a second one.
        for header in ["[ mcp_servers.figcraft ]", "[mcp_servers . figcraft] # FigCraft", "[\"mcp_servers\".'figcraft']"] {
            let existing = format!("{header}\ncommand = \"/old\"\ncwd = \"/w\"\n\n[x] # other\ny = 1\n");
            assert!(inspect_codex_toml(&existing).0, "{header}");
            let merged = merge_codex_toml(Some(&existing), "/bin/figcraft-cli", Some(47800)).unwrap();
            assert_eq!(merged.matches("mcp_servers").count(), 1, "{merged}");
            assert!(!merged.contains("/old") && merged.contains("cwd = \"/w\"") && merged.contains("[x] # other\ny = 1"), "{merged}");
            assert_eq!(inspect_codex_toml(&merged), (true, Some(47800)));
        }
        for not_ours in ["[mcp_servers.figcraft.env]", "[[mcp_servers.figcraft]]", "[\"mcp_servers.figcraft\"]", "[\"a\", \"b\"]"] {
            assert_ne!(is_figcraft_table(not_ours), Some(true), "{not_ours}");
        }

        // An array that never closes is refused instead of eating the rest of the file.
        let broken = "[mcp_servers.figcraft]\nargs = [\"a\",\n\n[x]\ny = 1\n";
        assert!(merge_codex_toml(Some(broken), "/bin/figcraft-cli", None).is_err());
    }

    #[test]
    fn merges_json_keeping_the_users_figcraft_settings() {
        let existing = r#"{"mcpServers": {"figcraft": {"command": "/old", "args": [], "env": {"FOO": "bar"}, "cwd": "/work"}}}"#;
        let merged = merge_json_config(Some(existing), "/bin/figcraft-cli", Some(47800)).unwrap();
        let val: Value = serde_json::from_str(&merged).unwrap();
        let entry = &val["mcpServers"]["figcraft"];
        assert_eq!(entry["command"], "/bin/figcraft-cli");
        assert_eq!(entry["env"]["FOO"], "bar");
        assert_eq!(entry["cwd"], "/work");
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
        assert!(win_toml.contains(r#"command = "C:\\Program Files\\FigCraft\\figcraft-cli.exe""#));
        assert_eq!(inspect_codex_toml(&win_toml), (true, Some(47800)));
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
