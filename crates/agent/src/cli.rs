//! Connections through an installed command-line agent: Claude Code, Codex or OpenCode.
//!
//! The person signs in to those programs with their own plan; FigCraft never sees that login. A
//! turn runs the program once, non-interactively, with FigCraft's tools attached over MCP
//! ([`crate::mcp_http`]) and its own built-in tools left out, and reads its JSON event stream. The
//! program keeps the conversation; the next turn resumes it by the session id it reported.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use crate::Usage;
use crate::config::ApiKind;

/// Whether a command-line agent can be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not found on this computer.
    Missing,
    /// Installed but not signed in.
    SignedOut(PathBuf),
    /// Installed and signed in (or the program could not tell; the first turn will).
    Ready(PathBuf),
    /// Installed, but asking it whether it is signed in failed: it didn't start, exited with an
    /// error or took too long. `repair` rebuilds the npm package that owns `program`, when one does
    /// ([`npm_repair`]); otherwise reinstalling it usually helps.
    Failed { program: PathBuf, repair: Option<String> },
}

/// Find the program: the `PATH` the app was started with, then the folders installers use (an app
/// opened from the Finder gets a short `PATH`, and on Windows a program installed while FigCraft
/// runs is on a `PATH` this process never sees).
pub fn locate(kind: ApiKind) -> Option<PathBuf> {
    let names = file_names(kind, cfg!(windows));
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = home() {
        for d in [".local/bin", ".opencode/bin", ".bun/bin", ".npm-global/bin", ".claude/local", ".cargo/bin", "bin", "scoop/shims"] {
            dirs.push(home.join(d));
        }
    }
    if cfg!(windows) {
        dirs.extend(windows_dirs(|v| std::env::var_os(v)));
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        dirs.push(PathBuf::from(d));
    }
    find_in(dirs, &names)
}

/// The folders Windows package managers put programs in: npm, pnpm (`bin` from pnpm 11, the folder
/// itself before), Scoop, Chocolatey and WinGet (its links for one user, then for everyone), from the
/// environment variables `var` reads (each skipped when its variable is unset).
fn windows_dirs(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Vec<PathBuf> {
    [
        ("LOCALAPPDATA", "Microsoft/WinGet/Links"),
        ("ProgramFiles", "WinGet/Links"),
        ("APPDATA", "npm"),
        ("PNPM_HOME", "bin"),
        ("PNPM_HOME", ""),
        ("LOCALAPPDATA", "pnpm/bin"),
        ("LOCALAPPDATA", "pnpm"),
        ("SCOOP", "shims"),
        ("ChocolateyInstall", "bin"),
        ("ProgramData", "chocolatey/bin"),
    ]
    .into_iter()
    .filter_map(|(v, d)| var(v).map(|root| PathBuf::from(root).join(d)))
    .collect()
}

/// The file names the program may have. On Windows, npm and pnpm install a `.cmd` launcher and no
/// `.exe`. A batch launcher can't carry a line break in an argument, so it is taken only for
/// OpenCode and Codex, whose request (with Codex's rules in it) can go on standard input
/// ([`prompt_on_stdin`]); Claude Code takes its multi-line rules as an argument.
fn file_names(kind: ApiKind, windows: bool) -> Vec<String> {
    let Some(name) = kind.program() else { return Vec::new() };
    if !windows {
        return vec![name.to_string()];
    }
    let mut names = vec![format!("{name}.exe")];
    if matches!(kind, ApiKind::OpenCode | ApiKind::Codex) {
        names.push(format!("{name}.cmd"));
    }
    names
}

/// The first of `names` in the first folder that has one, as Windows searches `PATH`: folder by
/// folder, an `.exe` before a `.cmd` in the same folder.
fn find_in(dirs: impl IntoIterator<Item = PathBuf>, names: &[String]) -> Option<PathBuf> {
    dirs.into_iter().find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.is_file()))
}

/// Whether the program is a Windows batch launcher (`.cmd` or `.bat`).
fn is_batch(program: &Path) -> bool {
    program.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// Whether the request goes to the program on standard input instead of as an argument: OpenCode
/// or Codex started through a batch launcher, whose command line can't carry a line break and is
/// cut off at about 8,000 characters.
fn prompt_on_stdin(turn: &Turn<'_>) -> bool {
    matches!(turn.kind, ApiKind::OpenCode | ApiKind::Codex) && is_batch(turn.program)
}

/// The request as the program reads it: Codex has no flag for added instructions, so its first
/// turn carries FigCraft's rules ahead of the prompt.
fn request(turn: &Turn<'_>) -> String {
    if turn.kind == ApiKind::Codex && turn.session.is_none() { format!("{}\n\n---\n\n{}", turn.system, turn.prompt) } else { turn.prompt.to_string() }
}

/// End the program. A batch launcher runs the program as a process of its own, so on Windows the
/// whole tree is ended: killing the command interpreter alone would leave the program running.
fn stop(child: &mut Child, program: &Path) {
    if cfg!(windows) && is_batch(program) {
        let taskkill = std::env::var_os("SystemRoot")
            .map(|r| PathBuf::from(r).join("System32").join("taskkill.exe"))
            .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
        let _ = hidden(&mut Command::new(taskkill))
            .args(["/T", "/F", "/PID"])
            .arg(child.id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Keep a console program from opening a console window of its own: FigCraft is a windowed app,
/// and on Windows every console program it starts would otherwise show one while it runs.
fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from)
}

/// Whether the program is there and signed in. Runs it briefly, so call it off the UI thread.
pub fn status(kind: ApiKind) -> Status {
    locate(kind).map_or(Status::Missing, |path| checked(kind, path))
}

/// Whether the program at `path` is signed in.
fn checked(kind: ApiKind, path: PathBuf) -> Status {
    let signed_in = match kind {
        ApiKind::ClaudeCode => output(&path, &["auth", "status"]).map(|o| {
            serde_json::from_str::<Value>(&o).ok().and_then(|v| v.get("loggedIn").and_then(Value::as_bool)).unwrap_or(!o.contains("Not logged in"))
        }),
        ApiKind::Codex => output(&path, &["login", "status"]).map(|o| !o.to_ascii_lowercase().contains("not logged in")),
        ApiKind::OpenCode => match opencode_auth_list(&path) {
            Some(o) => Some(opencode_signed_in(&o)),
            // A launcher left without its program (npm skipped OpenCode's install script) exits
            // with an error, which is no list of sign-ins.
            None => return Status::Failed { repair: npm_repair(&path, npm_global_prefix), program: path },
        },
        ApiKind::OpenAiCompletions | ApiKind::AnthropicMessages => None,
    };
    match signed_in {
        Some(false) => Status::SignedOut(path),
        _ => Status::Ready(path),
    }
}

/// What `opencode auth list` printed: as JSON (OpenCode 2), or as text when the program refused
/// `--format` (OpenCode 1). `None` when it couldn't answer.
fn opencode_auth_list(program: &Path) -> Option<String> {
    match finished(program, &["auth", "list", "--format", "json"], None)? {
        (true, o) => Some(o),
        _ => finished(program, &["auth", "list"], None).filter(|(ok, _)| *ok).map(|(_, o)| o),
    }
}

/// The command that runs the install script of the OpenCode package `program` is a launcher of
/// again, for an install that skipped it (npm 12 does unless allowed); installing the same version
/// again would leave the package as it is. Only for a launcher in the global folder `npm_prefix`
/// names, the one `npm rebuild -g` works on: other package managers (pnpm, for one) also write
/// launchers that lead into a `node_modules`, and npm wouldn't find their package. Every path the
/// launcher runs must lie in the package npm would rebuild, as a launcher in a folder npm shares
/// with another package manager may lead into that one's copy.
fn npm_repair(program: &Path, npm_prefix: impl FnOnce() -> Option<PathBuf>) -> Option<String> {
    // On Windows npm writes a `.cmd` launcher naming the package's folder; elsewhere a link to it.
    let targets = if is_batch(program) {
        launcher_targets(program, &String::from_utf8_lossy(&std::fs::read(program).ok()?))?
    } else {
        vec![std::fs::canonicalize(program).ok()?]
    };
    let names: Vec<String> = targets.iter().map(|t| t.to_string_lossy().replace('\\', "/")).collect();
    let package = ["@opencode/cli", "opencode-ai"].into_iter().find(|p| names.iter().any(|t| t.contains(&format!("node_modules/{p}/"))))?;
    // npm's global layout: launchers in the prefix and packages in `node_modules` on Windows,
    // elsewhere in `bin` and `lib/node_modules`.
    let prefix = npm_prefix()?;
    let (bin, modules) =
        if cfg!(windows) { (prefix.clone(), prefix.join("node_modules")) } else { (prefix.join("bin"), prefix.join("lib/node_modules")) };
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let in_bin = real(program.parent()?).is_some_and(|d| real(&bin) == Some(d));
    let package_dir = real(&modules.join(package))?;
    let owned = targets.iter().all(|t| real(t).is_some_and(|t| t.starts_with(&package_dir)));
    (in_bin && owned).then(|| format!("npm rebuild -g --allow-scripts={package} {package}"))
}

/// The paths into a `node_modules` that the Windows launcher `program` runs, read from its quoted
/// paths: relative to the launcher's folder (`%dp0%`, `%~dp0`) or absolute. `None` when one of them
/// can't be placed.
fn launcher_targets(program: &Path, text: &str) -> Option<Vec<PathBuf>> {
    let dir = program.parent()?;
    text.split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| s.contains("node_modules"))
        .map(|s| match ["%dp0%", "%~dp0"].iter().find_map(|v| s.find(v).map(|i| i + v.len())) {
            Some(rest) => s.get(rest..).map(|r| dir.join(r.trim_start_matches(['\\', '/']))),
            None => s.find(":\\").and_then(|i| s.get(i.checked_sub(1)?..)).map(PathBuf::from),
        })
        .collect()
}

/// The global folder npm installs into (`npm prefix -g`), from the npm on `PATH`.
fn npm_global_prefix() -> Option<PathBuf> {
    let npm = find_in(std::env::split_paths(&std::env::var_os("PATH")?), &[if cfg!(windows) { "npm.cmd" } else { "npm" }.to_string()])?;
    let (ok, out) = finished(&npm, &["prefix", "-g"], None)?;
    ok.then(|| out.lines().map(str::trim).find(|l| !l.is_empty()).map(PathBuf::from))?
}

/// Whether `opencode auth list` shows a sign-in. OpenCode 2 prints a JSON list of the integrations
/// with a connection (`--format json`); as text, each row ends with its type, `stored` or
/// `environment`, right after a source column that a long label fills. OpenCode 1 ends its saved
/// ones with a summary line (`1 credentials`) and its environment keys with another
/// (`1 environment variable`).
fn opencode_signed_in(out: &str) -> bool {
    if let Some(Ok(Value::Array(integrations))) = serde_json::Deserializer::from_str(out.trim_start()).into_iter::<Value>().next() {
        return !integrations.is_empty();
    }
    out.lines().map(plain).any(|l| {
        // Without the box-drawing marks the prompts draw around each line.
        let words: Vec<&str> = l.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).collect();
        match words.as_slice() {
            [n, "credentials"] | [n, "environment", "variable" | "variables"] => n.parse::<u32>().is_ok_and(|n| n > 0),
            // OpenCode 1's heading names the credentials file, whose path may hold any word.
            ["Credentials", ..] => false,
            [.., last] => last.ends_with("stored") || last.ends_with("environment"),
            [] => false,
        }
    })
}

/// `line` without its terminal colour codes (`ESC [ … m`).
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(char::is_ascii_alphabetic);
        } else {
            out.push(c);
        }
    }
    out
}

/// The models the program offers, when it can list them (OpenCode); `None` keeps the preset's.
pub fn models(kind: ApiKind) -> Option<Vec<String>> {
    if kind != ApiKind::OpenCode {
        return None;
    }
    let path = locate(kind)?;
    let out = output(&path, &["models"])?;
    let ids: Vec<String> = out.lines().map(str::trim).filter(|l| l.contains('/') && !l.contains(' ')).map(str::to_string).collect();
    if ids.is_empty() { None } else { Some(ids) }
}

/// Run `program args`, giving up after 20 seconds; its standard output, or `None`.
fn output(program: &Path, args: &[&str]) -> Option<String> {
    finished(program, args, None).map(|(_, s)| s)
}

/// Run `program args`: whether it exited successfully, and its standard output and error. `None`
/// when it couldn't start, took longer than 20 seconds, or `cancel` was set while it ran.
fn finished(program: &Path, args: &[&str], cancel: Option<&AtomicBool>) -> Option<(bool, String)> {
    let mut child = hidden(&mut Command::new(program)).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let mut stderr = child.stderr.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        let mut e = String::new();
        let _ = stderr.read_to_string(&mut e);
        let _ = tx.send(format!("{s}\n{e}"));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            break;
        }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left.min(Duration::from_millis(100))) {
            Ok(s) => {
                let ok = child.wait().is_ok_and(|s| s.success());
                return Some((ok, s));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    stop(&mut child, program);
    None
}

/// Everything one turn needs to start the program.
pub struct Turn<'a> {
    pub kind: ApiKind,
    pub program: &'a Path,
    pub model: &'a str,
    /// The conversation to continue, from the last turn.
    pub session: Option<&'a str>,
    pub prompt: &'a str,
    /// FigCraft's rules for the agent, added to the program's own.
    pub system: &'a str,
    pub mcp_url: &'a str,
    pub mcp_token: &'a str,
    /// The folder the program runs in (it keeps nothing of the person's there).
    pub workdir: &'a Path,
    /// Images the person attached to this request.
    pub images: &'a [crate::neutral::Image],
}

/// The token's environment variable for Codex, which reads a bearer token from one.
const TOKEN_ENV: &str = "FIGCRAFT_MCP_TOKEN";

/// The name FigCraft's server has in Codex. Codex merges the `-c` settings into the person's own
/// `config.toml`, so a name they already use (often `figcraft`, for FigCraft's MCP server started
/// over stdio) would get a `url` next to their `command` and fail to load.
const CODEX_SERVER: &str = "figcraft_app";

/// Whether this OpenCode can run a turn on a server of its own (`run --standalone`, OpenCode 2).
/// Without it, `run` joins the background service when one is running, and that service never sees
/// the agent and MCP server FigCraft hands over in `OPENCODE_CONFIG_CONTENT`: the turn fails with
/// "Agent not found". Asked once per program (`run --help`), because an OpenCode that doesn't know
/// the flag refuses it as an unknown argument. Stop (`cancel`) ends the question early.
fn opencode_standalone(program: &Path, cancel: &AtomicBool) -> bool {
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Mutex::default);
    if let Some(s) = known.lock().ok().and_then(|k| k.get(program).copied()) {
        return s;
    }
    let Some((ok, help)) = finished(program, &["run", "--help"], Some(cancel)) else { return false };
    let standalone = lists_standalone(&help);
    // Remembered only when the program answered: one that failed to start (or was stopped) is
    // asked again on the next turn, instead of losing the flag until FigCraft restarts.
    if ok && let Ok(mut k) = known.lock() {
        k.insert(program.to_path_buf(), standalone);
    }
    standalone
}

/// Whether `opencode run --help` lists the `--standalone` option.
fn lists_standalone(help: &str) -> bool {
    help.split(|c: char| c.is_whitespace() || c == ',').any(|w| w == "--standalone")
}

/// The command for one turn. `files` are the attached images written to disk, for the programs
/// that take images as files (Codex, OpenCode); Claude Code reads them from its input instead
/// ([`stdin_message`]). `standalone` runs an OpenCode turn on a server of its own
/// ([`opencode_standalone`]).
pub fn command(turn: &Turn<'_>, files: &[PathBuf], standalone: bool) -> Command {
    let mut cmd = Command::new(turn.program);
    hidden(&mut cmd);
    let piped = (turn.kind == ApiKind::ClaudeCode && !turn.images.is_empty()) || prompt_on_stdin(turn);
    cmd.current_dir(turn.workdir).stdin(if piped { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    match turn.kind {
        ApiKind::ClaudeCode => {
            let config = json!({"mcpServers": {"figcraft": {
                "type": "http",
                "url": turn.mcp_url,
                "headers": {"Authorization": format!("Bearer {}", turn.mcp_token)},
            }}});
            cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
            // Only FigCraft's tools: no shell, no file edits, no other MCP servers.
            cmd.args(["--strict-mcp-config", "--mcp-config"]).arg(config.to_string());
            cmd.args(["--tools", "", "--allowedTools", "mcp__figcraft", "--disable-slash-commands"]);
            cmd.arg("--append-system-prompt").arg(turn.system);
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.arg("--resume").arg(s);
            }
            if piped {
                // The request, images included, arrives as one message on standard input.
                cmd.args(["--input-format", "stream-json"]);
            } else {
                cmd.arg("--").arg(turn.prompt);
            }
        }
        ApiKind::Codex => {
            cmd.env(TOKEN_ENV, turn.mcp_token);
            // `exec`'s own options come before `resume`: that subcommand doesn't take them, and a
            // resumed turn must keep the read-only sandbox.
            cmd.arg("exec");
            cmd.args(["--json", "--skip-git-repo-check", "--sandbox", "read-only"]);
            cmd.arg("-c").arg(format!("mcp_servers.{CODEX_SERVER}.url={}", toml_string(turn.mcp_url)));
            cmd.arg("-c").arg(format!("mcp_servers.{CODEX_SERVER}.bearer_token_env_var={}", toml_string(TOKEN_ENV)));
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.args(["resume", s]);
            }
            for f in files {
                cmd.arg("--image").arg(f);
            }
            // `-` reads the request from standard input.
            cmd.arg("--").arg(if piped { "-".to_string() } else { request(turn) });
        }
        ApiKind::OpenCode => {
            let config = json!({
                "$schema": "https://opencode.ai/config.json",
                "mcp": {"figcraft": {
                    "type": "remote",
                    "url": turn.mcp_url,
                    "enabled": true,
                    "headers": {"Authorization": format!("Bearer {}", turn.mcp_token)},
                }},
                "agent": {"figcraft": {
                    "description": "Designs in the open FigCraft window",
                    "mode": "primary",
                    "prompt": turn.system,
                    "tools": {"*": false, "figcraft_*": true},
                }},
            });
            cmd.env("OPENCODE_CONFIG_CONTENT", config.to_string());
            cmd.arg("run");
            if standalone {
                // A server of the turn's own, started with FigCraft's config. The conversation
                // still resumes: sessions are kept in OpenCode's shared data folder.
                cmd.arg("--standalone");
            }
            cmd.args(["--format", "json", "--agent", "figcraft"]);
            if !turn.model.trim().is_empty() {
                cmd.arg("--model").arg(turn.model.trim());
            }
            if let Some(s) = turn.session {
                cmd.arg("--session").arg(s);
            }
            for f in files {
                cmd.arg("--file").arg(f);
            }
            if !piped {
                cmd.arg("--").arg(turn.prompt);
            }
        }
        ApiKind::OpenAiCompletions | ApiKind::AnthropicMessages => {}
    }
    cmd
}

/// Claude Code's input when the request carries images: one user message, text and images.
pub fn stdin_message(turn: &Turn<'_>) -> String {
    let mut content = vec![json!({"type": "text", "text": turn.prompt})];
    for i in turn.images {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": i.mime, "data": i.data}}));
    }
    json!({"type": "user", "message": {"role": "user", "content": content}}).to_string()
}

/// A folder of copies made for one run, removed when it is dropped (after the program has exited).
struct Staged(Option<PathBuf>);

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take()
            && let Err(e) = std::fs::remove_dir_all(&dir)
        {
            log::warn!("can't remove the staged images: {}", e.kind());
        }
    }
}

/// Write the attached images where the program can read them, in a folder of this run's own that
/// goes away with `staged`; their paths, in order.
fn write_images(turn: &Turn<'_>, staged: &mut Staged) -> Result<Vec<PathBuf>, String> {
    if turn.images.is_empty() || turn.kind == ApiKind::ClaudeCode {
        return Ok(Vec::new());
    }
    use base64::Engine as _;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = turn.workdir.join("attachments").join(format!("{stamp}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("can't make the image folder: {}", e.kind()))?;
    staged.0 = Some(dir.clone());
    let mut out = Vec::new();
    for (n, i) in turn.images.iter().enumerate() {
        let ext = match i.mime.as_str() {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        };
        let bytes = base64::engine::general_purpose::STANDARD.decode(i.data.as_bytes()).map_err(|e| format!("an attached image is damaged: {e}"))?;
        let path = dir.join(format!("{n}.{ext}"));
        std::fs::write(&path, bytes).map_err(|e| format!("can't write an attached image: {}", e.kind()))?;
        out.push(path);
    }
    Ok(out)
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One thing read off the program's event stream.
#[derive(Clone, Debug, PartialEq)]
pub enum Parsed {
    /// The conversation id to resume next time.
    Session(String),
    Text(String),
    /// Tokens this event used (added to the turn's total).
    Usage(Usage),
    Error(String),
}

/// Reads one program's JSON lines into [`Parsed`] events.
pub struct Parser {
    kind: ApiKind,
    /// Claude Code sends text twice (deltas, then the whole message); once deltas came, the whole
    /// message is skipped.
    deltas: bool,
    /// Whether any text was given yet, so a later block starts a new paragraph.
    wrote: bool,
}

impl Parser {
    pub fn new(kind: ApiKind) -> Self {
        Self { kind, deltas: false, wrote: false }
    }

    fn text(&mut self, out: &mut Vec<Parsed>, t: &str, new_block: bool) {
        if t.is_empty() {
            return;
        }
        if new_block && self.wrote {
            out.push(Parsed::Text("\n\n".into()));
        }
        self.wrote = true;
        out.push(Parsed::Text(t.to_string()));
    }

    pub fn line(&mut self, line: &str) -> Vec<Parsed> {
        let mut out = Vec::new();
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return out };
        let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
        let n = |x: &Value, p: &str| x.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        match self.kind {
            ApiKind::ClaudeCode => match ty {
                "system" if s("/subtype") == "init" => out.push(Parsed::Session(s("/session_id"))),
                "stream_event" => {
                    let e = &v["event"];
                    match e.get("type").and_then(Value::as_str) {
                        Some("content_block_start") if e.pointer("/content_block/type").and_then(Value::as_str) == Some("text") => {
                            self.deltas = true;
                            let t = e.pointer("/content_block/text").and_then(Value::as_str).unwrap_or("");
                            if self.wrote {
                                out.push(Parsed::Text("\n\n".into()));
                            }
                            self.wrote = true;
                            if !t.is_empty() {
                                out.push(Parsed::Text(t.to_string()));
                            }
                        }
                        Some("content_block_delta") if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") => {
                            self.deltas = true;
                            self.wrote = true;
                            let t = e.pointer("/delta/text").and_then(Value::as_str).unwrap_or("");
                            if !t.is_empty() {
                                out.push(Parsed::Text(t.to_string()));
                            }
                        }
                        _ => {}
                    }
                }
                "assistant" if !self.deltas => {
                    for block in v.pointer("/message/content").and_then(Value::as_array).into_iter().flatten() {
                        if block.get("type").and_then(Value::as_str) == Some("text") {
                            let t = block.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                            self.text(&mut out, &t, true);
                        }
                    }
                }
                "result" => {
                    if !s("/session_id").is_empty() {
                        out.push(Parsed::Session(s("/session_id")));
                    }
                    let u = &v["usage"];
                    let input = n(u, "/input_tokens") + n(u, "/cache_creation_input_tokens") + n(u, "/cache_read_input_tokens");
                    out.push(Parsed::Usage(Usage { input, output: n(u, "/output_tokens") }));
                    if v.get("is_error").and_then(Value::as_bool).unwrap_or(false) {
                        let why = if s("/result").is_empty() { s("/subtype") } else { s("/result") };
                        out.push(Parsed::Error(why));
                    }
                }
                _ => {}
            },
            ApiKind::OpenCode => {
                if let Some(id) = v.get("sessionID").and_then(Value::as_str) {
                    out.push(Parsed::Session(id.to_string()));
                }
                match ty {
                    "text" => {
                        let t = s("/part/text");
                        self.text(&mut out, &t, true);
                    }
                    "step_finish" => {
                        let tk = &v["part"]["tokens"];
                        let input = n(tk, "/input") + n(tk, "/cache/read") + n(tk, "/cache/write");
                        out.push(Parsed::Usage(Usage { input, output: n(tk, "/output") + n(tk, "/reasoning") }));
                    }
                    "error" => {
                        let why = [s("/error/data/message"), s("/error/message"), s("/message")].into_iter().find(|m| !m.is_empty());
                        out.push(Parsed::Error(why.unwrap_or_else(|| line.chars().take(300).collect())));
                    }
                    _ => {}
                }
            }
            ApiKind::Codex => match ty {
                "thread.started" => out.push(Parsed::Session(s("/thread_id"))),
                "item.completed" if s("/item/type") == "agent_message" => {
                    let t = s("/item/text");
                    self.text(&mut out, &t, true);
                }
                "turn.completed" => {
                    let u = &v["usage"];
                    out.push(Parsed::Usage(Usage { input: n(u, "/input_tokens"), output: n(u, "/output_tokens") }));
                }
                "turn.failed" => out.push(Parsed::Error(s("/error/message"))),
                "error" => out.push(Parsed::Error(s("/message"))),
                _ => {}
            },
            ApiKind::OpenAiCompletions | ApiKind::AnthropicMessages => {}
        }
        out
    }
}

/// What a finished run reports.
pub struct Outcome {
    pub session: Option<String>,
    pub usage: Usage,
    pub stopped: bool,
    /// The error to show, when the run failed.
    pub error: Option<String>,
}

/// Run one turn to the end, streaming text through `on_text`; Stop kills the program.
pub fn run(turn: &Turn<'_>, on_text: &mut dyn FnMut(&str), cancel: &Arc<AtomicBool>) -> Outcome {
    let mut outcome = Outcome { session: turn.session.map(str::to_string), usage: Usage::default(), stopped: false, error: None };
    if let Err(e) = std::fs::create_dir_all(turn.workdir) {
        log::warn!("can't create the working folder: {}", e.kind());
    }
    let name = turn.kind.label();
    // Declared before the child, so the copies outlive it: removed after it has exited.
    let mut staged = Staged(None);
    let files = match write_images(turn, &mut staged) {
        Ok(f) => f,
        Err(e) => {
            outcome.error = Some(e);
            return outcome;
        }
    };
    let standalone = turn.kind == ApiKind::OpenCode && opencode_standalone(turn.program, cancel);
    // Stop pressed while OpenCode was asked: the turn doesn't start.
    if cancel.load(Ordering::Relaxed) {
        outcome.stopped = true;
        return outcome;
    }
    let mut child = match command(turn, &files, standalone).spawn() {
        Ok(c) => c,
        Err(e) => {
            outcome.error = Some(format!("can't start {name}: {}", e.kind()));
            return outcome;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write as _;
        let message = if prompt_on_stdin(turn) { request(turn) } else { stdin_message(turn) };
        // Closing standard input after the message ends the request.
        std::thread::spawn(move || {
            if let Err(e) = stdin.write_all(message.as_bytes()).and_then(|()| stdin.write_all(b"\n")) {
                log::warn!("can't send the message to the program: {e}");
            }
        });
    }
    let (tx, rx) = channel::<String>();
    if let Some(stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = match line {
                    Ok(l) => l,
                    Err(e) => {
                        log::warn!("can't read the program's output: {e}");
                        break;
                    }
                };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
    }
    let (etx, erx) = channel::<String>();
    if let Some(mut stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            let _ = etx.send(s);
        });
    }
    let mut parser = Parser::new(turn.kind);
    let mut failed: Vec<String> = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child, turn.program);
            outcome.stopped = true;
            return outcome;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                for p in parser.line(&line) {
                    match p {
                        Parsed::Session(s) if !s.is_empty() => outcome.session = Some(s),
                        Parsed::Session(_) => {}
                        Parsed::Text(t) => on_text(&t),
                        Parsed::Usage(u) => {
                            outcome.usage.input = outcome.usage.input.saturating_add(u.input);
                            outcome.usage.output = outcome.usage.output.saturating_add(u.output);
                        }
                        Parsed::Error(e) if !e.is_empty() => failed.push(e),
                        Parsed::Error(_) => {}
                    }
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // The program closed its output but may still be running: Stop keeps working until it exits.
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            stop(&mut child, turn.program);
            outcome.stopped = true;
            return outcome;
        }
        match child.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => break Err(e),
        }
    };
    let stderr = erx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|e| {
        log::debug!("no stderr text from the program: {e}");
        String::new()
    });
    if !failed.is_empty() {
        outcome.error = Some(format!("{name}: {}", failed.join("; ")));
    } else if let Ok(s) = status
        && !s.success()
    {
        let tail = failure(&stderr);
        outcome.error = Some(if tail.is_empty() { format!("{name} exited with {s}") } else { format!("{name}: {tail}") });
    }
    outcome
}

/// Why a program that exited with an error failed, from its standard error, on one line of at most
/// 400 characters. A report that starts with an `Error:` line and goes on over more lines (Codex's
/// "Error: … / Caused by: / …") is kept whole from that line on, its causes after a colon; otherwise
/// the last line that isn't empty.
fn failure(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let start = lines.iter().rposition(|l| l.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("error:")));
    let text = match start {
        Some(i) => {
            let mut text = lines[i][6..].trim().to_string();
            let mut cause = false;
            for l in &lines[i + 1..] {
                if l.eq_ignore_ascii_case("caused by:") {
                    cause = true;
                    continue;
                }
                let sep = if std::mem::take(&mut cause) { ": " } else { " " };
                if !text.is_empty() {
                    text.push_str(sep);
                }
                text.push_str(l);
            }
            text
        }
        None => lines.last().copied().unwrap_or("").to_string(),
    };
    text.chars().take(400).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(p: &[Parsed]) -> String {
        p.iter()
            .filter_map(|x| match x {
                Parsed::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn claude_code_text_arrives_once_and_blocks_are_paragraphs() {
        let mut p = Parser::new(ApiKind::ClaudeCode);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"system","subtype":"init","session_id":"s-1"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Making "}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a card."}}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Making a card."}]}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Done."}}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"session_id":"s-1","usage":{"input_tokens":3,"cache_read_input_tokens":10,"output_tokens":5}}"#,
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "Making a card.\n\nDone.");
        assert!(all.contains(&Parsed::Session("s-1".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Usage(u) if u.input > u.output)));
        assert!(!all.iter().any(|x| matches!(x, Parsed::Error(_))));
    }

    #[test]
    fn a_failed_claude_code_run_says_why() {
        let mut p = Parser::new(ApiKind::ClaudeCode);
        let out = p.line(r#"{"type":"result","subtype":"error","is_error":true,"result":"Not logged in · Please run /login","usage":{}}"#);
        assert!(out.iter().any(|x| matches!(x, Parsed::Error(e) if e.contains("login"))));
    }

    #[test]
    fn opencode_parts_become_text_usage_and_a_session() {
        let mut p = Parser::new(ApiKind::OpenCode);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"step_start","sessionID":"ses_1","part":{"type":"step-start"}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"First."}}"#,
            r#"{"type":"text","sessionID":"ses_1","part":{"type":"text","text":"Second."}}"#,
            r#"{"type":"step_finish","sessionID":"ses_1","part":{"tokens":{"input":70,"output":3,"reasoning":2,"cache":{"read":5,"write":0}}}}"#,
            "not json",
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "First.\n\nSecond.");
        assert!(all.contains(&Parsed::Session("ses_1".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Usage(u) if u.input == 75 && u.output == 5)));
    }

    #[test]
    fn codex_messages_and_failures_are_read() {
        let mut p = Parser::new(ApiKind::Codex);
        let mut all = Vec::new();
        for line in [
            r#"{"type":"thread.started","thread_id":"th-9"}"#,
            r#"{"type":"item.completed","item":{"id":"i0","type":"reasoning","text":"thinking"}}"#,
            r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Built it."}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":20,"output_tokens":4}}"#,
            r#"{"type":"turn.failed","error":{"message":"usage limit reached"}}"#,
        ] {
            all.extend(p.line(line));
        }
        assert_eq!(texts(&all), "Built it.", "reasoning is not the answer");
        assert!(all.contains(&Parsed::Session("th-9".into())));
        assert!(all.iter().any(|x| matches!(x, Parsed::Error(e) if e.contains("limit"))));
    }

    #[test]
    fn claude_code_gets_only_figcraft_tools() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: ApiKind::ClaudeCode,
            program: Path::new("claude"),
            model: "",
            session: Some("s-1"),
            prompt: "--dangerous-looking prompt",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cmd = command(&turn, &[], false);
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = |flag: &str| args.iter().position(|a| a == flag).map(|i| args[i + 1].clone());
        assert_eq!(at("--tools").as_deref(), Some(""), "no built-in tools");
        assert_eq!(at("--allowedTools").as_deref(), Some("mcp__figcraft"));
        assert!(args.contains(&"--strict-mcp-config".to_string()), "no other MCP servers");
        assert_eq!(at("--resume").as_deref(), Some("s-1"));
        assert_eq!(at("--").as_deref(), Some("--dangerous-looking prompt"), "the prompt is never read as a flag");
        assert!(!args.iter().any(|a| a == "--model"), "the default model");
    }

    #[test]
    fn a_resumed_codex_turn_keeps_the_read_only_sandbox() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: ApiKind::Codex,
            program: Path::new("codex"),
            model: "",
            session: Some("th-1"),
            prompt: "again",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args: Vec<String> = command(&turn, &[], false).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = |a: &str| args.iter().position(|x| x == a);
        let resume = at("resume").expect("resumes");
        assert!(at("--sandbox").is_some_and(|i| i < resume && args[i + 1] == "read-only"), "{args:?}");
        assert!(at("--json").is_some_and(|i| i < resume));
    }

    #[test]
    fn codex_gets_figcraft_under_a_name_of_its_own() {
        // A person's `config.toml` often has `[mcp_servers.figcraft]` with `command` and `args`;
        // Codex merges `-c` settings into it, and a `url` there fails as "not supported for stdio".
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: ApiKind::Codex,
            program: Path::new("codex"),
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args: Vec<String> = command(&turn, &[], false).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let set: Vec<&String> = args.windows(2).filter(|w| w[0] == "-c").map(|w| &w[1]).collect();
        assert!(set.iter().all(|s| !s.starts_with("mcp_servers.figcraft.")), "{set:?}");
        assert!(set.contains(&&format!("mcp_servers.{CODEX_SERVER}.url=\"http://127.0.0.1:1/mcp\"")), "{set:?}");
        assert!(set.contains(&&format!("mcp_servers.{CODEX_SERVER}.bearer_token_env_var=\"{TOKEN_ENV}\"")), "{set:?}");
    }

    #[test]
    fn a_failed_program_says_the_whole_reason() {
        let codex =
            "Error: failed to load bootstrap configuration\n\nCaused by:\n    url is not supported for stdio\n    in `mcp_servers.figcraft`\n";
        assert_eq!(failure(codex), "failed to load bootstrap configuration: url is not supported for stdio in `mcp_servers.figcraft`");
        assert_eq!(failure("warming up\nERROR: no network\n"), "no network");
        assert_eq!(failure("starting\nsomething went wrong\n\n"), "something went wrong", "no Error: line keeps the last line");
        assert_eq!(failure("Error: first\nretrying\nError: second\n"), "second", "the last report");
        assert_eq!(failure(""), "");
        assert_eq!(failure(&format!("Error: {}", "é".repeat(500))).chars().count(), 400);
    }

    #[test]
    fn attached_images_reach_each_program_its_own_way() {
        let dir = std::env::temp_dir();
        let images = [crate::neutral::Image { mime: "image/png".into(), data: "AAAA".into() }];
        let mut turn = Turn {
            kind: ApiKind::ClaudeCode,
            program: Path::new("claude"),
            model: "",
            session: None,
            prompt: "like this",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &images,
        };
        let args = |c: &Command| c.get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let claude = args(&command(&turn, &[], false));
        assert!(claude.windows(2).any(|w| w == ["--input-format", "stream-json"]), "Claude Code reads the request from its input");
        assert!(!claude.contains(&"like this".to_string()), "the prompt is in the message, not an argument");
        let message: Value = serde_json::from_str(&stdin_message(&turn)).expect("json");
        assert_eq!(message.pointer("/message/content/1/type").and_then(Value::as_str), Some("image"));
        turn.kind = ApiKind::OpenCode;
        let file = PathBuf::from("/tmp/a.png");
        assert!(args(&command(&turn, std::slice::from_ref(&file), false)).windows(2).any(|w| w == ["--file", "/tmp/a.png"]));
        turn.kind = ApiKind::Codex;
        assert!(args(&command(&turn, std::slice::from_ref(&file), false)).windows(2).any(|w| w == ["--image", "/tmp/a.png"]));
    }

    #[test]
    fn opencode_runs_on_a_server_of_its_own_when_it_can() {
        let dir = std::env::temp_dir();
        let turn = Turn {
            kind: ApiKind::OpenCode,
            program: Path::new("opencode"),
            model: "deepseek/deepseek-flash",
            session: Some("ses_1"),
            prompt: "hi",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args = |standalone: bool| command(&turn, &[], standalone).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let own = args(true);
        assert_eq!(own[..2], ["run", "--standalone"], "{own:?}");
        assert!(own.windows(2).any(|w| w == ["--agent", "figcraft"]));
        assert!(own.windows(2).any(|w| w == ["--session", "ses_1"]), "the conversation still resumes");
        assert!(own.ends_with(&["--".to_string(), "hi".to_string()]));
        let shared = args(false);
        assert!(!shared.contains(&"--standalone".to_string()), "an OpenCode without the flag would refuse it");
        assert_eq!(shared, own.iter().filter(|a| *a != "--standalone").cloned().collect::<Vec<_>>());
        let config = command(&turn, &[], true)
            .get_envs()
            .find(|(k, _)| *k == "OPENCODE_CONFIG_CONTENT")
            .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
            .expect("the config goes with the turn");
        let config: Value = serde_json::from_str(&config).expect("json");
        assert!(config.pointer("/agent/figcraft").is_some() && config.pointer("/mcp/figcraft/url").is_some());
    }

    #[test]
    fn the_standalone_flag_is_read_from_opencodes_help() {
        let v2 = "opencode run [message..]\n\nOptions:\n      --standalone  run on a server of its own  [boolean]\n      --server      server URL  [string]";
        assert!(lists_standalone(v2));
        assert!(lists_standalone("  -s, --standalone  [boolean]"));
        let v1 = "opencode run [message..]\n\nOptions:\n      --share   share the session  [boolean]\n      --attach  attach to a running server  [string]";
        assert!(!lists_standalone(v1));
        assert!(!lists_standalone("--standalone-ish"));
        assert!(!lists_standalone(""));
    }

    #[test]
    fn a_failed_standalone_question_is_asked_again() {
        // The first `run --help` fails (as when OpenCode couldn't start); the next one answers.
        let dir = std::env::temp_dir().join(format!("figcraft-cli-probe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        #[cfg(windows)]
        let program = {
            let p = dir.join("opencode.cmd");
            let body = "@echo off\nif not exist \"%~dp0asked\" (\n  type nul > \"%~dp0asked\"\n  exit /b 1\n)\necho       --standalone  run on a server of its own\n";
            std::fs::write(&p, body.replace('\n', "\r\n")).expect("write");
            p
        };
        #[cfg(not(windows))]
        let program = {
            use std::os::unix::fs::PermissionsExt as _;
            let p = dir.join("opencode");
            let body = "#!/bin/sh\nd=$(dirname \"$0\")\nif [ ! -e \"$d/asked\" ]; then : > \"$d/asked\"; exit 1; fi\necho '      --standalone  run on a server of its own'\n";
            std::fs::write(&p, body).expect("write");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            p
        };
        let cancel = AtomicBool::new(false);
        assert!(!opencode_standalone(&program, &cancel), "the failed question");
        assert!(opencode_standalone(&program, &cancel), "asked again, not remembered as missing");
        std::fs::remove_file(&program).expect("remove");
        assert!(opencode_standalone(&program, &cancel), "an answer is remembered");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stop_before_the_turn_starts_starts_nothing() {
        let dir = std::env::temp_dir().join(format!("figcraft-cli-stopped-{}", std::process::id()));
        let turn = Turn {
            kind: ApiKind::OpenCode,
            program: &dir.join("missing-opencode"),
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(true)));
        assert!(outcome.stopped, "stopped, not started");
        assert_eq!(outcome.error, None, "the missing program was never started");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn programs_start_without_a_console_window() {
        // `Command` can't report its creation flags, so the program tells whether its console has a
        // window on screen. Started as usual from a terminal it would share that terminal's visible
        // window, or get a new visible one when there is no terminal.
        let program =
            launcher_named("hidden", "probe.cmd", "@powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"%~dp0probe.ps1\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let script = dir.join("probe.ps1");
        let body = r#"Add-Type -Name W -Namespace N -MemberDefinition '
[DllImport("kernel32.dll")] public static extern System.IntPtr GetConsoleWindow();
[DllImport("user32.dll")] public static extern bool IsWindowVisible(System.IntPtr h);'
$w = [N.W]::GetConsoleWindow()
"console=$w visible=$([N.W]::IsWindowVisible($w))"
"#;
        std::fs::write(&script, body.replace('\n', "\r\n")).expect("write");
        let out = output(&program, &[]).expect("the launcher ran");
        assert!(out.contains("console=") && out.contains("visible=False"), "no window on screen: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_package_manager_launcher_is_found_on_windows() {
        let root = std::env::temp_dir().join(format!("figcraft-cli-locate-{}", std::process::id()));
        let (shims, native) = (root.join("pnpm"), root.join("native"));
        std::fs::create_dir_all(&shims).expect("dir");
        std::fs::create_dir_all(&native).expect("dir");
        for f in [shims.join("opencode.cmd"), shims.join("codex.cmd"), native.join("opencode.exe")] {
            std::fs::write(f, "").expect("write");
        }
        let names = file_names(ApiKind::OpenCode, true);
        assert_eq!(find_in([shims.clone()], &names), Some(shims.join("opencode.cmd")), "a launcher-only install");
        assert_eq!(find_in([shims.clone(), native.clone()], &names), Some(shims.join("opencode.cmd")), "the earlier folder wins");
        std::fs::write(shims.join("opencode.exe"), "").expect("write");
        assert_eq!(find_in([shims.clone()], &names), Some(shims.join("opencode.exe")), "an .exe before a .cmd in one folder");
        assert_eq!(find_in([shims.clone()], &file_names(ApiKind::Codex, true)), Some(shims.join("codex.cmd")), "Codex installed by pnpm or npm");
        std::fs::write(shims.join("claude.cmd"), "").expect("write");
        assert_eq!(find_in([shims.clone()], &file_names(ApiKind::ClaudeCode, true)), None, "its rules don't fit a batch command line");
        assert!(file_names(ApiKind::OpenCode, false).iter().all(|n| !n.contains('.')), "no extension elsewhere");
        assert!(file_names(ApiKind::Codex, false).iter().all(|n| !n.contains('.')), "no extension elsewhere");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_package_manager_folder_off_the_path_is_searched_on_windows() {
        // npm's global folder, as when OpenCode was installed after FigCraft started.
        let appdata = std::env::temp_dir().join(format!("figcraft-cli-appdata-{}", std::process::id()));
        std::fs::create_dir_all(appdata.join("npm")).expect("dir");
        std::fs::write(appdata.join("npm").join("opencode.cmd"), "").expect("write");
        let dirs = windows_dirs(|v| (v == "APPDATA").then(|| appdata.clone().into_os_string()));
        assert_eq!(find_in(dirs, &file_names(ApiKind::OpenCode, true)), Some(appdata.join("npm").join("opencode.cmd")));
        assert!(windows_dirs(|_| None).is_empty(), "an unset variable adds no folder");
        // WinGet links a portable install into a folder of its own, for one user or for everyone.
        for (var, links) in [("LOCALAPPDATA", appdata.join("Microsoft/WinGet/Links")), ("ProgramFiles", appdata.join("WinGet/Links"))] {
            std::fs::create_dir_all(&links).expect("dir");
            std::fs::write(links.join("opencode.exe"), "").expect("write");
            let dirs = windows_dirs(|v| (v == var).then(|| appdata.clone().into_os_string()));
            assert_eq!(find_in(dirs, &file_names(ApiKind::OpenCode, true)), Some(links.join("opencode.exe")), "WinGet through {var}");
        }
        // pnpm 11 puts its launchers in `bin` under its home, by default `%LOCALAPPDATA%\pnpm`.
        let bin = appdata.join("pnpm").join("bin");
        std::fs::create_dir_all(&bin).expect("dir");
        std::fs::write(bin.join("codex.cmd"), "").expect("write");
        let dirs = windows_dirs(|v| (v == "LOCALAPPDATA").then(|| appdata.clone().into_os_string()));
        assert_eq!(find_in(dirs, &file_names(ApiKind::Codex, true)), Some(bin.join("codex.cmd")), "pnpm 11's default folder");
        let dirs = windows_dirs(|v| (v == "PNPM_HOME").then(|| appdata.join("pnpm").into_os_string()));
        assert_eq!(find_in(dirs, &file_names(ApiKind::Codex, true)), Some(bin.join("codex.cmd")), "pnpm 11 with its home set");
        let _ = std::fs::remove_dir_all(&appdata);
    }

    #[test]
    fn opencode_sign_ins_are_read_from_either_version() {
        let dim = "\u{1b}[90m";
        let v1_saved = format!("┌  Credentials {dim}~/.local/share/opencode/auth.json\n│\n●  Anthropic {dim}oauth\n│\n└  1 credentials\n");
        assert!(opencode_signed_in(&v1_saved), "OpenCode 1, signed in");
        let v1_none = format!("┌  Credentials {dim}~/.local/share/opencode/auth.json\n│\n└  0 credentials\n");
        assert!(!opencode_signed_in(&v1_none), "OpenCode 1, signed out");
        let v1_env = format!("{v1_none}\n┌  Environment\n│\n●  Anthropic {dim}ANTHROPIC_API_KEY\n│\n└  1 environment variable\n");
        assert!(opencode_signed_in(&v1_env), "OpenCode 1, a key in the environment");
        assert!(opencode_signed_in(&format!("OpenCode Go  {dim}stored\n")), "OpenCode 2, a saved account");
        let odd_path = format!("┌  Credentials {dim}D:/stored environment/opencode/auth.json\n│\n└  0 credentials\n");
        assert!(!opencode_signed_in(&odd_path), "words in the credentials file's path are no sign-in");
        let counted_path = format!("┌  Credentials {dim}D:/Team 1 environment files/opencode/auth.json\n│\n└  0 credentials\n");
        assert!(!opencode_signed_in(&counted_path), "a count in the path is no summary line");
        assert!(!opencode_signed_in(&format!("●  Stored notes {dim}oauth\n")), "the type ends the row, not a name");
        // OpenCode 2 pads the source to 28 characters; a longer label runs into the type.
        assert!(opencode_signed_in("OpenCode Go  Production team OpenCode accountstored\n"), "OpenCode 2, a long label");
        assert!(!opencode_signed_in("No authenticated integrations\n"), "OpenCode 2, signed out");
        let json = r#"[{ "id": "opencode-go", "name": "OpenCode Go", "connections": [{ "type": "credential", "label": "work" }] }]"#;
        assert!(opencode_signed_in(&format!("{json}\n\n")), "OpenCode 2 as JSON, signed in");
        assert!(!opencode_signed_in("[]\n\n"), "OpenCode 2 as JSON, signed out");
    }

    #[test]
    fn an_opencode_that_cannot_answer_is_reported_as_failed() {
        let missing = std::env::temp_dir().join("figcraft-cli-no-such-opencode").join("opencode.exe");
        assert_eq!(checked(ApiKind::OpenCode, missing.clone()), Status::Failed { program: missing, repair: None }, "it couldn't start");
        #[cfg(windows)]
        {
            // A launcher for OpenCode 2 whose install script was skipped: an error, no list. It is
            // outside npm's global folder, so no npm command is offered.
            let body = "@rem \"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\"\n@echo Error: the postinstall script was not run. 1>&2\n@exit /b 1\n";
            let stub = launcher_named("opencode-stub", "opencode.cmd", body);
            assert_eq!(checked(ApiKind::OpenCode, stub.clone()), Status::Failed { program: stub.clone(), repair: None }, "it exited with an error");
            let _ = std::fs::remove_dir_all(stub.parent().expect("dir"));
        }
    }

    /// npm's and pnpm's global layouts on Windows: a `.cmd` launcher per program, leading into the
    /// package's folder.
    #[cfg(windows)]
    #[test]
    fn the_repair_rebuilds_the_npm_package_that_owns_the_launcher() {
        let root = std::env::temp_dir().join(format!("figcraft-cli-repair-{}", std::process::id()));
        let (npm, pnpm) = (root.join("npm"), root.join("pnpm"));
        // A launcher in `dir` for the program in `package` (under `dir`), which is put in place.
        let shim = |dir: &Path, name: &str, package: &str| {
            let bin = dir.join(package.replace('/', "\\")).join("bin");
            std::fs::create_dir_all(&bin).expect("dir");
            std::fs::write(bin.join("opencode.exe"), "").expect("write");
            let p = dir.join(name);
            std::fs::write(&p, format!("\"%dp0%\\{}\\bin\\opencode.exe\" %*", package.replace('/', "\\"))).expect("write");
            p
        };
        let in_npm = || Some(npm.clone());
        let v1 = shim(&npm, "v1.cmd", "node_modules/opencode-ai");
        assert_eq!(npm_repair(&v1, in_npm).as_deref(), Some("npm rebuild -g --allow-scripts=opencode-ai opencode-ai"), "OpenCode 1");
        let v2 = shim(&npm, "v2.cmd", "node_modules/@opencode/cli");
        assert_eq!(npm_repair(&v2, in_npm).as_deref(), Some("npm rebuild -g --allow-scripts=@opencode/cli @opencode/cli"), "OpenCode 2");
        assert_eq!(npm_repair(&v2, || None), None, "no npm to ask");
        assert_eq!(npm_repair(&v2, || Some(pnpm.clone())), None, "another npm prefix wouldn't find it");
        let other = shim(&npm, "other.cmd", "apps/opencode");
        assert_eq!(npm_repair(&other, in_npm), None, "not an OpenCode package");
        // pnpm keeps global packages in a store of its own, which `npm rebuild -g` never sees.
        let by_pnpm = shim(&pnpm, "opencode.cmd", "global/5/node_modules/@opencode/cli");
        assert_eq!(npm_repair(&by_pnpm, in_npm), None, "pnpm's launcher, npm's prefix");
        assert_eq!(npm_repair(&by_pnpm, || Some(pnpm.clone())), None, "pnpm's launcher, npm prefix set to pnpm's folder");
        // pnpm writing its launcher into npm's folder, next to npm's own copy of the package: a
        // rebuild would mend npm's copy and leave the launcher's broken.
        let shared = npm.join("opencode.cmd");
        let pnpm_program = pnpm.join("global\\5\\node_modules\\@opencode\\cli\\bin\\opencode.exe");
        std::fs::write(&shared, format!("\"{}\" %*", pnpm_program.display())).expect("write");
        assert!(npm.join("node_modules\\@opencode\\cli").is_dir(), "npm has its own copy");
        assert_eq!(npm_repair(&shared, in_npm), None, "pnpm's launcher in npm's folder");
        std::fs::write(&shared, "\"%dp0%\\node_modules\\@opencode\\cli\\bin\\opencode.exe\" %*").expect("write");
        assert!(npm_repair(&shared, in_npm).is_some(), "npm's own launcher there");
        std::fs::write(&shared, "\"%dp0%\\node_modules\\@opencode\\cli\\bin\\missing.exe\" %*").expect("write");
        assert_eq!(npm_repair(&shared, in_npm), None, "a target that isn't there");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn opencode_takes_the_request_on_its_input_through_a_launcher() {
        let dir = std::env::temp_dir();
        let long = "x".repeat(10_000);
        let mut turn = Turn {
            kind: ApiKind::OpenCode,
            program: Path::new("C:/pnpm/opencode.cmd"),
            model: "",
            session: None,
            prompt: "first line\nsecond line",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args = |t: &Turn<'_>| command(t, &[], false).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert!(!args(&turn).iter().any(|a| a.contains('\n')), "a batch launcher can't pass a line break");
        turn.prompt = &long;
        assert!(!args(&turn).iter().any(|a| a.len() >= long.len()), "nor a command line that long");
        turn.program = Path::new("C:/bin/opencode.exe");
        assert!(args(&turn).ends_with(&["--".to_string(), long.clone()]), "a program takes it as an argument");
    }

    #[test]
    fn codex_takes_the_request_on_its_input_through_a_launcher() {
        let dir = std::env::temp_dir();
        let mut turn = Turn {
            kind: ApiKind::Codex,
            program: Path::new("C:/pnpm/codex.cmd"),
            model: "",
            session: None,
            prompt: "first line\nsecond line",
            system: "rules\nmore rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let args = |t: &Turn<'_>| command(t, &[], false).get_args().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>();
        let first = args(&turn);
        assert!(!first.iter().any(|a| a.contains('\n')), "a batch launcher can't pass a line break");
        assert!(first.ends_with(&["--".to_string(), "-".to_string()]), "{first:?}");
        assert_eq!(request(&turn), "rules\nmore rules\n\n---\n\nfirst line\nsecond line", "the first turn carries the rules");
        turn.session = Some("th-1");
        let resumed = args(&turn);
        assert!(resumed.ends_with(&["--".to_string(), "-".to_string()]), "{resumed:?}");
        assert_eq!(request(&turn), "first line\nsecond line");
        turn.program = Path::new("C:/bin/codex.exe");
        assert!(args(&turn).ends_with(&["--".to_string(), "first line\nsecond line".to_string()]), "a program takes it as an argument");
    }

    /// A launcher named `file`, in a folder of its own, written from `body`.
    #[cfg(windows)]
    fn launcher_named(name: &str, file: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("figcraft-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join(file);
        std::fs::write(&path, body.replace('\n', "\r\n")).expect("write");
        path
    }

    /// A launcher named like OpenCode's, in a folder of its own, written from `body`. It answers
    /// the `run --help` question a turn asks first ([`opencode_standalone`]) without running `body`.
    #[cfg(windows)]
    fn launcher(name: &str, body: &str) -> PathBuf {
        launcher_named(name, "opencode.cmd", &format!("@if \"%2\"==\"--help\" exit /b 0\n{body}"))
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_launcher_receives_the_rules_and_the_whole_request() {
        // Writes its arguments and its input where the test can read them.
        let program = launcher_named("codex-input", "codex.cmd", "@echo %* > \"%~dp0args.txt\"\n@findstr \"^\" > \"%~dp0got.txt\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let prompt = "make a card & a \"button\" at 100%\nthen a second line";
        let turn = Turn {
            kind: ApiKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt,
            system: "rules\nmore rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(outcome.error, None);
        let got = std::fs::read_to_string(dir.join("got.txt")).expect("the launcher ran");
        assert_eq!(got.lines().collect::<Vec<_>>(), request(&turn).lines().collect::<Vec<_>>());
        let args = std::fs::read_to_string(dir.join("args.txt")).expect("the launcher ran");
        assert!(args.contains("read-only") && args.trim_end().ends_with("-- -"), "{args}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_that_cant_load_its_config_shows_why() {
        let program = launcher_named(
            "codex-config",
            "codex.cmd",
            "@echo Error: failed to load bootstrap configuration 1>&2\n@echo. 1>&2\n@echo Caused by: 1>&2\n@echo     url is not supported for stdio 1>&2\n@echo     in `mcp_servers.figcraft` 1>&2\n@exit /b 1\n",
        );
        let dir = program.parent().expect("dir").to_path_buf();
        let turn = Turn {
            kind: ApiKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt: "hi",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(
            outcome.error.as_deref(),
            Some("Codex: failed to load bootstrap configuration: url is not supported for stdio in `mcp_servers.figcraft`")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_launcher_receives_the_whole_request() {
        let program = launcher("input", "@findstr \"^\" > \"%~dp0got.txt\"\n");
        let dir = program.parent().expect("dir").to_path_buf();
        let prompt = format!("make a card & a \"button\" at 100%\n{}", "y".repeat(9_000));
        let turn = Turn {
            kind: ApiKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: &prompt,
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let outcome = run(&turn, &mut |_| {}, &Arc::new(AtomicBool::new(false)));
        assert_eq!(outcome.error, None);
        let got = std::fs::read_to_string(dir.join("got.txt")).expect("the launcher ran");
        assert_eq!(got.lines().collect::<Vec<_>>(), prompt.lines().collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn stop_ends_what_a_launcher_started() {
        // The launcher waits on one program of its own, which leaves a mark if it outlives Stop.
        let program = launcher(
            "stop",
            "@powershell -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 4; Set-Content -LiteralPath '%~dp0late.txt' -Value late\"\n",
        );
        let dir = program.parent().expect("dir").to_path_buf();
        let turn = Turn {
            kind: ApiKind::OpenCode,
            program: &program,
            model: "",
            session: None,
            prompt: "go",
            system: "rules",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let later = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            later.store(true, Ordering::Relaxed);
        });
        assert!(run(&turn, &mut |_| {}, &cancel).stopped);
        std::thread::sleep(Duration::from_secs(4));
        assert!(!dir.join("late.txt").exists(), "the program the launcher started kept running");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs the Codex installed on this computer, signed in, through the launcher pnpm or npm
    /// installed: `cargo test -p figcraft-agent --lib real_codex -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs Codex installed by pnpm or npm and signed in"]
    fn real_codex_signs_in_and_answers_a_multi_line_request_through_its_launcher() {
        let status = status(ApiKind::Codex);
        let Status::Ready(program) = status else { panic!("Codex is not ready: {status:?}") };
        assert!(is_batch(&program), "not a launcher: {}", program.display());
        eprintln!("signed in; launcher: {}", program.display());
        let dir = std::env::temp_dir().join(format!("figcraft-cli-real-codex-{}", std::process::id()));
        let mut turn = Turn {
            kind: ApiKind::Codex,
            program: &program,
            model: "",
            session: None,
            prompt: "Reply with the two words on the next two lines, joined by one space, and nothing else:\nALPHA\nBRAVO",
            system: "This is a test of FigCraft.\nAnswer briefly; \"quotes\" & 100% stay as they are.",
            mcp_url: "http://127.0.0.1:1/mcp",
            mcp_token: "t",
            workdir: &dir,
            images: &[],
        };
        let mut text = String::new();
        let first = run(&turn, &mut |t| text.push_str(t), &Arc::new(AtomicBool::new(false)));
        assert_eq!(first.error, None);
        assert!(text.contains("ALPHA BRAVO"), "{text:?}");
        let session = first.session.expect("a session to resume");
        turn.session = Some(&session);
        turn.prompt = "Which word came first?\nAnswer with that one word.";
        let mut again = String::new();
        let second = run(&turn, &mut |t| again.push_str(t), &Arc::new(AtomicBool::new(false)));
        assert_eq!(second.error, None);
        assert!(again.contains("ALPHA"), "{again:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
