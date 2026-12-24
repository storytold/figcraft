//! `figcraft-cli`: FigCraft without a window. Inspect, export, convert and render documents, run
//! command scripts, list commands, serve MCP on stdio, publish plugins to a server's plugin
//! directory, publish code connect mappings to a design file and measure performance. `run` is the
//! whole program, so it can be tested in-process as well as through the binary. The conventions are
//! RFC-0018's: exit 0, 1 (a command failed) or 2 (a usage error), results on stdout,
//! `error: <message>` on stderr.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Writes a line to `$io.out`. A closed pipe (`figcraft-cli commands | head`) is not worth an error:
/// the rest of the output is dropped.
macro_rules! outln {
    ($io:expr) => {
        drop(writeln!($io.out))
    };
    ($io:expr, $($arg:tt)*) => {
        drop(writeln!($io.out, $($arg)*))
    };
}

/// Writes a line to `$io.err`.
macro_rules! errln {
    ($io:expr, $($arg:tt)*) => {
        drop(writeln!($io.err, $($arg)*))
    };
}

mod args;
mod diff;
mod files;
mod live;
mod perf;

use std::ffi::OsString;
use std::io::Write;

use args::{Cli, Command, ConnectCommand, McpArgs, PluginCommand, RootArgs};
use serde_json::{Value, json};

/// The automation roots a file subcommand was given, if any. Omitting both leaves the run
/// unconfined, as before; giving either confines every file the subcommand touches (#833).
fn roots_of(r: &RootArgs) -> CliResult<Option<figcraft_engine::file_access::Roots>> {
    if r.automation_read_root.is_empty() && r.automation_write_root.is_empty() {
        return Ok(None);
    }
    Ok(Some(figcraft_engine::file_access::Roots::new(&r.automation_read_root, &r.automation_write_root).map_err(CliError::Failed)?))
}

/// Runs `f` confined to the roots `r` carries.
fn confined<R>(r: &RootArgs, f: impl FnOnce() -> CliResult<R>) -> CliResult<R> {
    let roots = roots_of(r)?.map(std::sync::Arc::new);
    figcraft_engine::file_access::confined(roots.as_ref(), f)
}

/// Why a command did not succeed. The variant is the exit code: a usage error is 2, a failure 1.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// Bad arguments found after parsing (an output extension no format writes): exit code 2.
    #[error("{0}")]
    Usage(String),
    /// The operation failed: exit code 1.
    #[error("{0}")]
    Failed(String),
}

/// The two output streams a command writes to: results to `out`, diagnostics to `err`.
pub(crate) struct Io<'a> {
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

impl From<String> for CliError {
    fn from(s: String) -> Self {
        CliError::Failed(s)
    }
}

pub type CliResult<T> = Result<T, CliError>;

fn dispatch(cli: Cli, io: &mut Io) -> CliResult<i32> {
    check(&cli.command)?;
    // Headless MCP is always confined (AGENTS.md: agent entry points refuse to start without both
    // roots, unless the ArtCraft Launcher's switch lets agents in, which gives them the agent
    // folders); checked before the fonts are scanned, so a usage error comes back at once.
    let mcp_plan = match &cli.command {
        Command::Mcp(a) => Some(mcp_plan(a, &live::allowed)?),
        _ => None,
    };
    if !cli.no_system_fonts {
        // Text lays out with the installed fonts, like the desktop app, so headless renders and
        // auto layout sizes match what users see.
        figcraft_text::scan_system_fonts_on_demand();
    } else {
        // Nothing scans them then, not even a `.sketch` import matching its fonts.
        figcraft_text::opt_out_of_system_fonts();
    }
    match cli.command {
        Command::Info(a) => confined(&a.roots, || files::info(&a.file, a.json, io)),
        Command::Diff(a) => confined(&a.roots, || diff::diff(&a.a, &a.b, a.json, io)),
        Command::Export(a) => {
            let target = files::Target {
                print: a.print(),
                vd_compat: a.vd_compat,
                scale: a.scale.scale,
                format: a.format,
                page: a.page,
                node: a.node,
                strict: a.strict,
                layout: a.layout,
                vector_drawables: !a.no_vector_drawables,
                replace: a.replace,
            };
            confined(&a.roots, || files::export(&a.file, &a.out, &target, io))
        }
        Command::Convert(a) => confined(&a.roots, || files::convert(&a.input, &a.output, &a.library, a.strict, io)),
        Command::Render(a) => confined(&a.roots, || files::render(&a.file, &a.out, a.scale.scale, a.page.as_deref(), io)),
        Command::Run(a) => confined(&a.roots, || files::run_script(&a.script, a.input.as_deref(), a.out.as_deref(), a.strict, io)),
        Command::Commands(a) => commands(&a, io),
        // `--attach` conflicts with the roots: the app runs the commands, only its own roots can confine them.
        Command::Mcp(_) => mcp(mcp_plan.ok_or_else(|| CliError::Failed("no MCP plan".into()))?, io),
        Command::Plugin { command: PluginCommand::Publish(a) } => publish_plugin(&a.folder, &a.server, a.key.as_deref(), io),
        Command::Connect { command: ConnectCommand::Publish(a) } => {
            confined(&a.roots, || files::connect_publish(&a.file, &a.mappings, a.dry_run, io))
        }
        Command::Perf(a) => {
            let sizes: Vec<usize> = a.layers.into_iter().map(|n| n.clamp(10, 2_000_000)).collect();
            let instances: Vec<usize> = a.instances.into_iter().filter(|n| *n > 0).map(|n| n.min(100_000)).collect();
            perf::run(&sizes, &instances, !cli.no_system_fonts, io)
        }
    }
}

/// How many `commands --filter` matches are shown with their parameters; more are listed one a line.
const FILTER_SHOWN: usize = 10;

/// `commands`: the ids given, everything (`--all`, `--json`), the matches of `--filter`, or else an
/// overview of ids and labels grouped by prefix, short enough to read whole.
fn commands(a: &args::CommandsArgs, io: &mut Io) -> CliResult<i32> {
    use figcraft_engine::CommandSpec;
    if !a.ids.is_empty() {
        let list = a
            .ids
            .iter()
            .map(|id| {
                figcraft_engine::find_command(id)
                    .ok_or_else(|| CliError::Failed(figcraft_engine::EngineError::UnknownCommand(id.clone()).to_string()))
            })
            .collect::<CliResult<Vec<&CommandSpec>>>()?;
        print_commands(&list, a.json, io);
        return Ok(0);
    }
    let f = a.filter.as_deref().map(str::to_lowercase).unwrap_or_default();
    let matching = |params: bool| -> Vec<&CommandSpec> {
        figcraft_engine::all_commands()
            .iter()
            .filter(|c| {
                f.is_empty()
                    || c.id.to_lowercase().contains(&f)
                    || c.label.to_lowercase().contains(&f)
                    || (params && c.params.to_lowercase().contains(&f))
            })
            .collect()
    };
    if a.json || a.all {
        print_commands(&matching(true), a.json, io);
    } else if f.is_empty() {
        overview(io);
    } else {
        let mut list = matching(false);
        if list.is_empty() {
            list = matching(true);
        }
        if list.len() <= FILTER_SHOWN {
            print_commands(&list, false, io);
        } else {
            for c in &list {
                outln!(io, "{}  {}", c.id, c.label);
            }
            outln!(io, "\n{} commands match; `figcraft-cli commands ID...` shows their parameters", list.len());
        }
    }
    Ok(0)
}

/// Every command id, a line per prefix, with its label unless each of its words is already in the
/// id (`select: next (Select next sibling), …`, but `branch: merge, …` for Merge branch).
fn overview(io: &mut Io) {
    let all = figcraft_engine::all_commands();
    let mut groups: std::collections::BTreeMap<&str, Vec<String>> = std::collections::BTreeMap::new();
    for c in all {
        let (prefix, rest) = c.id.split_once('.').unwrap_or(("", c.id));
        let id = c.id.to_lowercase();
        let restates = c.label.split(|ch: char| !ch.is_alphanumeric()).all(|w| id.contains(&w.to_lowercase()));
        let entry = if restates { rest.to_string() } else { format!("{rest} ({})", c.label) };
        groups.entry(prefix).or_default().push(entry);
    }
    for (prefix, entries) in groups {
        outln!(io, "{prefix}: {}", entries.join(", "));
    }
    outln!(
        io,
        "\n{} commands. `figcraft-cli commands ID...` shows parameters, `--filter TEXT` searches, `--all` lists every command with its parameters, `--json` for machines.",
        all.len()
    );
}

/// `list` with labels, shortcuts, undoable flags (`*`) and parameters, as text or JSON.
fn print_commands(list: &[&figcraft_engine::CommandSpec], as_json: bool, io: &mut Io) {
    if as_json {
        let v: Vec<Value> = list
            .iter()
            .map(|c| json!({"id": c.id, "label": c.label, "params": c.params, "menu": c.menu(), "shortcut": c.shortcut(), "undoable": c.history}))
            .collect();
        outln!(io, "{}", serde_json::to_string_pretty(&v).unwrap_or_default());
        return;
    }
    for c in list {
        let sc = c.shortcut().map(|s| format!(" ({s})")).unwrap_or_default();
        let undo = if c.history { "*" } else { "" };
        outln!(io, "{}{undo}  {}{sc}\n    {}", c.id, c.label, c.params);
    }
}

/// Publish the plugin folder `folder` to the plugin directory at `server` (the key from the address
/// or `FIGCRAFT_SERVER_KEY`); never prints the key.
fn publish_plugin(folder: &str, server: &str, key: Option<&str>, io: &mut Io) -> CliResult<i32> {
    let address = server.split('?').next().unwrap_or_default().to_string();
    let server = match key.map(str::trim) {
        Some(key) if !server.contains("key=") && !key.is_empty() => format!("{address}?key={key}"),
        _ => server.to_string(),
    };
    let mut h = figcraft_mcp::Headless::new();
    use figcraft_mcp::Backend as _;
    let r = h.call("engine.execute", json!({"command": "plugin.directory.publish", "params": {"path": folder, "server": server}}))?;
    let e = &r["published"];
    outln!(
        io,
        "Published {} {} ({}) to {address}: {} bytes, SHA-256 {}",
        e["name"].as_str().unwrap_or_default(),
        e["version"].as_str().unwrap_or_default(),
        e["id"].as_str().unwrap_or_default(),
        e["bytes"],
        e["sha256"].as_str().unwrap_or_default()
    );
    Ok(0)
}

/// How `figcraft-cli mcp` serves.
enum McpPlan {
    /// `--attach ADDR`: the app started with `--control`, its token read from the file it wrote.
    Attach { addr: String, timeout: Option<std::time::Duration> },
    /// No window: `--headless`, or agents may not use FigCraft (`live::allowed`).
    Headless(figcraft_engine::file_access::Roots),
    /// The open window while agents may use FigCraft (`live::allowed`), otherwise headless (#2740).
    Live(live::Options),
}

/// What `a` asks for. `allowed` says whether agents may use the open window, given the app's
/// settings folder (the launcher's switch with the suite's `AI-MCP` flag, the person's consent in
/// the app without it); it is asked only when it decides (no `--attach`, no `--headless`).
fn mcp_plan(a: &McpArgs, allowed: &dyn Fn(&std::path::Path) -> bool) -> CliResult<McpPlan> {
    let timeout = a.timeout.map(std::time::Duration::from_secs);
    if let Some(addr) = &a.attach {
        return Ok(McpPlan::Attach { addr: addr.clone(), timeout });
    }
    // Every route needs both roots (rule 18); the window's only while its agent folders lie inside.
    let roots = mcp_roots(&a.roots, &a.automation_allow_servers)?;
    let config_dir = live::settings_dir();
    match config_dir {
        Some(config_dir) if !a.headless && allowed(&config_dir) => {
            let servers = allowed_servers(&a.automation_allow_servers)?;
            let path = |d: &String| std::path::PathBuf::from(d);
            let launch = std::env::current_exe().ok().and_then(|cli| craft_control::agents::launcher(&cli, "figcraft"));
            Ok(McpPlan::Live(live::Options {
                config_dir,
                roots,
                read_roots: a.roots.automation_read_root.iter().map(path).collect(),
                write_roots: a.roots.automation_write_root.iter().map(path).collect(),
                servers,
                timeout,
                launch,
                when_closed: a.when_closed,
                consent: Box::new(live::allows),
            }))
        }
        _ => Ok(McpPlan::Headless(roots)),
    }
}

fn mcp(plan: McpPlan, io: &mut Io) -> CliResult<i32> {
    let (backend, roots): (Box<dyn figcraft_mcp::Backend>, _) = match plan {
        McpPlan::Attach { addr, timeout } => {
            errln!(
                io,
                "figcraft-cli: `mcp --attach` is deprecated and goes in a future release: `figcraft-cli mcp` with the automation roots finds the open FigCraft window while agents may use it"
            );
            let no_app = |e: std::io::Error| format!("can't reach the FigCraft app at {addr}: {e} (start it with `figcraft --control PORT`)");
            let mut b = figcraft_mcp::Attached::connect(&addr).map_err(no_app)?;
            if let Some(token) = attach_token(&addr, &live::control_app()) {
                b = b.with_token(token);
            }
            let b = match timeout {
                Some(t) => b.with_timeout(t).map_err(no_app)?,
                None => b,
            };
            (Box::new(b), None)
        }
        McpPlan::Headless(roots) => (Box::new(figcraft_mcp::Headless::new()), Some(roots)),
        // Each route confines itself: the window by the app's own roots, a headless session by its folders.
        McpPlan::Live(options) => (Box::new(live::LiveBackend::new(options)), None),
    };
    errln!(io, "figcraft MCP server ({}) on stdio", backend.describe());
    if let Some(r) = &roots {
        errln!(io, "file access confined to {}", r.to_json());
    }
    let mut server = figcraft_mcp::Server::new(backend).with_roots(roots);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    server.serve(stdin.lock(), stdout.lock()).map_err(|e| format!("stdio: {e}"))?;
    Ok(0)
}

/// The token `--attach ADDR` sends: for a loopback address the token file the app on this machine
/// wrote for that port (or `FIGCRAFT_CONTROL_TOKEN`); for any other host only
/// `FIGCRAFT_CONTROL_TOKEN`, since this machine's token file belongs to this machine's app.
fn attach_token(addr: &str, app: &craft_control::auth::App) -> Option<String> {
    let (host, port) = addr.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let loopback = host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if loopback { app.client_token(port, None).map(|t| t.token) } else { app.env_token() }
}

/// The roots a headless MCP session is confined to: both kinds are required, and the servers in
/// `allowed_servers` (ws:// or wss:// addresses without a query or key) are the only ones
/// `collab.join`, `collab.publish` and `collab.share` may reach.
fn mcp_roots(roots: &RootArgs, allowed_servers: &[String]) -> CliResult<figcraft_engine::file_access::Roots> {
    if roots.automation_read_root.is_empty() || roots.automation_write_root.is_empty() {
        return Err(CliError::Usage("mcp requires both --automation-read-root and --automation-write-root".into()));
    }
    let roots = figcraft_engine::file_access::Roots::new(&roots.automation_read_root, &roots.automation_write_root).map_err(CliError::Failed)?;
    Ok(roots.with_allowed_servers(self::allowed_servers(allowed_servers)?))
}

/// `--automation-allow-server`: ws:// or wss:// server URLs without a query or key.
fn allowed_servers(allowed_servers: &[String]) -> CliResult<Vec<String>> {
    allowed_servers
        .iter()
        .map(|server| figcraft_collab_net::Endpoint::allowlisted(server).map_err(|why| CliError::Usage(format!("--automation-allow-server {why}"))))
        .collect()
}

/// What the arguments can't say alone: an output that would replace its input needs `--in-place`.
fn check(command: &Command) -> CliResult<()> {
    let refuse = |flag: &str, path: &str, input: &str, allowed: bool| -> CliResult<()> {
        if !same_file(path, input) {
            return Ok(());
        }
        if allowed {
            return Ok(());
        }
        Err(CliError::Usage(format!("{flag} {path} is the input, which it would replace: choose another file, or pass --in-place")))
    };
    // `--strict` holds a writer to what it reports, so it is refused where nothing would be checked.
    let unchecked = |what: &str, formats: &str| {
        Err(CliError::Usage(format!("--strict checks {formats}, the formats that report what they leave out; {what} isn't one of them")))
    };
    // `--layout android` writes Vector Drawables, which report what they leave out; other layouts write PNGs.
    let layout_xml = |a: &args::ExportArgs| a.layout.as_deref() == Some("android") && !a.no_vector_drawables;
    let layout = |a: &args::ExportArgs| a.layout.clone().filter(|l| l != "flat");
    match command {
        Command::Export(a) if a.no_vector_drawables && a.layout.as_deref() != Some("android") => {
            return Err(CliError::Usage("--no-vector-drawables goes only with --layout android".into()));
        }
        Command::Export(a) if a.replace && a.layout.as_deref() != Some("android") => {
            return Err(CliError::Usage("--replace goes only with --layout android".into()));
        }
        Command::Export(a) if a.strict && !layout_xml(a) && (layout(a).is_some() || !files::export_reports_losses(a.format.as_deref(), &a.out)) => {
            let what = layout(a).map_or_else(|| format!("--out {}", a.out), |l| format!("--layout {l}"));
            return unchecked(&what, "fig, jam, penpot, xml, mp4 and webm exports and --layout android");
        }
        Command::Export(a)
            if a.strict
                && a.vd_compat == figcraft_doc::VdCompat::Ignore
                && (layout_xml(a) || files::export_writes_xml(a.format.as_deref(), &a.out)) =>
        {
            return Err(CliError::Usage("--strict can't check --vd-compat ignore, which drops what it can't draw without saying so".into()));
        }
        // With --library, --strict also holds the conversion to linking every frame.
        Command::Convert(a) if a.strict && a.library.is_empty() && !files::save_reports_losses(&a.output) => {
            return unchecked(&format!("OUT {}", a.output), ".fig, .jam, .penpot and .figcraft output");
        }
        Command::Run(a) if a.strict && !a.out.as_deref().is_some_and(files::save_reports_losses) => {
            return unchecked(&format!("--out {}", a.out.as_deref().unwrap_or("")), ".fig, .jam, .penpot and .figcraft output");
        }
        _ => {}
    }
    match command {
        Command::Convert(a) => {
            refuse("OUT", &a.output, &a.input, a.in_place)?;
            // A library other files link to is never replaced by the conversion, --in-place or not.
            if let Some(library) = a.library.iter().find(|library| same_file(&a.output, library)) {
                return Err(CliError::Usage(format!("OUT {} is the --library {library}, which it would replace: choose another file", a.output)));
            }
        }
        Command::Run(a) => {
            if let (Some(out), Some(input)) = (&a.out, &a.input) {
                refuse("--out", out, input, a.in_place)?;
            }
        }
        Command::Export(a) => refuse("--out", &a.out, &a.file, false)?,
        Command::Render(a) => refuse("--out", &a.out, &a.file, false)?,
        _ => {}
    }
    if let Command::Convert(a) = command
        && a.in_place
        && !same_file(&a.output, &a.input)
    {
        return Err(CliError::Usage("--in-place is for an OUT that is the IN, and this is another file".into()));
    }
    if let Command::Run(a) = command
        && a.in_place
        && !matches!((&a.out, &a.input), (Some(out), Some(input)) if same_file(out, input))
    {
        return Err(CliError::Usage("--in-place is for an --out that is the --in file, and this is another file".into()));
    }
    Ok(())
}

/// Whether two paths name the same existing file, through links and `.` and `..`.
fn same_file(a: &str, b: &str) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Run the CLI on its arguments (without the program name), writing results to `out` and
/// diagnostics to `err`. Returns the process exit code: 0 on success, 1 on failure, 2 for a usage
/// error. Help and the version go to `out`, exit 0. `mcp` speaks MCP on the process's own stdin
/// and stdout.
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let argv: Vec<OsString> = std::iter::once(OsString::from("figcraft-cli")).chain(args.into_iter().map(Into::into)).collect();
    let cli = match args::parse(argv) {
        Ok(cli) => cli,
        Err(e) => {
            // Help and `--version` on stdout with 0, usage errors on stderr with 2.
            let to: &mut dyn Write = if e.use_stderr() { err } else { out };
            let _ = write!(to, "{}", e.render());
            return e.exit_code();
        }
    };
    let mut io = Io { out, err };
    // Paths and imported/plugin errors may carry terminal controls; keep diagnostics printable.
    match dispatch(cli, &mut io) {
        Ok(code) => code,
        Err(e @ CliError::Usage(_)) => {
            errln!(io, "error: {}\n\nFor more information, try '--help'.", files::plain(&e.to_string()));
            2
        }
        Err(e @ CliError::Failed(_)) => {
            errln!(io, "error: {}", files::plain(&e.to_string()));
            1
        }
    }
}

#[cfg(test)]
mod mcp_roots_tests {
    use super::{CliError, McpPlan, attach_token, mcp_plan, mcp_roots};
    use crate::args::{McpArgs, RootArgs};

    fn args(attach: Option<&str>, headless: bool, read: &[&str], write: &[&str]) -> McpArgs {
        let own = |d: &[&str]| d.iter().map(|s| s.to_string()).collect();
        McpArgs {
            attach: attach.map(str::to_string),
            headless,
            when_closed: None,
            timeout: None,
            automation_allow_servers: Vec::new(),
            roots: RootArgs { automation_read_root: own(read), automation_write_root: own(write) },
        }
    }

    // #2740: plain `mcp` serves the open window while agents may use FigCraft (the person's consent
    // in the app, or with the AI-MCP flag the ArtCraft Launcher's switch), and a headless session
    // otherwise; every route needs both roots (rule 18), whatever the person allows.
    #[test]
    fn mcp_needs_both_roots_on_every_route() {
        let on = |_: &std::path::Path| true;
        let off = |_: &std::path::Path| false;
        let never = |_: &std::path::Path| -> bool { panic!("the switch decides nothing here") };
        for (read, write) in [(&[][..], &[][..]), (&["in"][..], &[][..]), (&[][..], &["out"][..])] {
            assert!(matches!(mcp_plan(&args(None, false, read, write), &on), Err(CliError::Usage(_))), "allowed, {read:?} {write:?}");
            assert!(matches!(mcp_plan(&args(None, false, read, write), &off), Err(CliError::Usage(_))));
            assert!(matches!(mcp_plan(&args(None, true, read, write), &never), Err(CliError::Usage(_))), "--headless needs both roots");
        }
        assert!(matches!(mcp_plan(&args(Some("127.0.0.1:7979"), false, &[], &[]), &never), Ok(McpPlan::Attach { .. })));

        let dir = std::env::temp_dir().join(format!("figcraft-cli-mcp-plan-{}", std::process::id()));
        for sub in ["in", "out", "more"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let at = |sub: &str| dir.join(sub).to_string_lossy().into_owned();
        let (read, write) = ([at("in")], [at("out"), at("more")]);
        let (read, write) = (read.each_ref().map(String::as_str), write.each_ref().map(String::as_str));
        assert!(matches!(mcp_plan(&args(None, false, &read, &write), &off), Ok(McpPlan::Headless(_))));
        // Needs a settings folder to find the app in; every test machine has a platform folder.
        let Ok(McpPlan::Live(live)) = mcp_plan(&args(None, false, &read, &write), &on) else { panic!("live") };
        assert_eq!(live.read_roots, [dir.join("in")]);
        assert_eq!(live.write_roots, [dir.join("out"), dir.join("more")], "every write root is kept");
        // `--when-closed` overrides the app's setting for this session.
        let mut closed = args(None, false, &read, &write);
        closed.when_closed = Some(figcraft_engine::WhenAppClosed::Error);
        let Ok(McpPlan::Live(live)) = mcp_plan(&closed, &on) else { panic!("live") };
        assert_eq!(live.when_closed, Some(figcraft_engine::WhenAppClosed::Error));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // #2783: every client configuration docs/mcp.md shows starts without the launcher's switch, and
    // gives both roots whether or not agents are on in FigCraft (rule 18); a placeholder folder that
    // doesn't exist may fail, a missing flag may not.
    #[test]
    fn documented_client_configurations_start_without_the_launcher() {
        let docs = include_str!("../../../docs/mcp.md");
        let configs: Vec<Vec<String>> = docs
            .split("\"args\": ")
            .skip(1)
            .map(|rest| serde_json::Deserializer::from_str(rest).into_iter::<Vec<String>>().next().unwrap().unwrap())
            .chain(
                docs.lines()
                    .filter_map(|l| l.split_once("figcraft-cli mcp").filter(|_| l.starts_with("claude mcp add")))
                    .map(|(_, rest)| std::iter::once("mcp").chain(rest.split_whitespace()).map(str::to_string).collect()),
            )
            .collect();
        assert!(configs.len() >= 5, "{configs:?}");
        for args in configs {
            let argv = std::iter::once("figcraft-cli".to_string()).chain(args.iter().cloned()).map(Into::into).collect();
            let Ok(crate::args::Cli { command: crate::args::Command::Mcp(a), .. }) = crate::args::parse(argv) else { panic!("{args:?}") };
            assert!(!matches!(mcp_plan(&a, &|_| false), Err(CliError::Usage(_))), "{args:?}");
            assert!(!matches!(mcp_plan(&a, &|_| true), Err(CliError::Usage(_))), "{args:?} with agents on in FigCraft");
        }
    }

    fn token_folder() -> Option<std::path::PathBuf> {
        Some(std::env::temp_dir().join(format!("figcraft-cli-attach-token-{}", std::process::id())))
    }

    // This machine's token file goes only to this machine's app, never to another host on the same
    // port.
    #[test]
    fn attach_sends_the_local_token_only_to_loopback() {
        let app = craft_control::auth::App { name: "FigCraft", data_dir: token_folder, env: |_| None, utc: |s| s.to_string(), default_port: 7979 };
        let file = app.token_path(7979).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "local-token\n").unwrap();
        for local in ["127.0.0.1:7979", "localhost:7979", "[::1]:7979"] {
            assert_eq!(attach_token(local, &app).as_deref(), Some("local-token"), "{local}");
        }
        for remote in ["192.168.0.2:7979", "example.com:7979", "[2001:db8::1]:7979"] {
            assert_eq!(attach_token(remote, &app), None, "{remote}");
        }
        let _ = std::fs::remove_dir_all(token_folder().unwrap());
    }

    #[test]
    fn headless_mcp_requires_both_roots_and_allowlist_cannot_carry_a_key() {
        let server = "wss://figcraft.example.com/".to_string();
        let no_roots = RootArgs { automation_read_root: Vec::new(), automation_write_root: Vec::new() };
        assert!(matches!(mcp_roots(&no_roots, &[]), Err(CliError::Usage(_))));
        assert!(matches!(mcp_roots(&no_roots, std::slice::from_ref(&server)), Err(CliError::Usage(_))));

        let path = std::env::temp_dir().join(format!("figcraft-cli-roots-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let root = path.to_string_lossy().into_owned();
        let read_only = RootArgs { automation_read_root: vec![root.clone()], automation_write_root: Vec::new() };
        assert!(matches!(mcp_roots(&read_only, &[]), Err(CliError::Usage(_))));
        let roots = RootArgs { automation_read_root: Vec::new(), automation_write_root: vec![path.to_string_lossy().into_owned()] };
        assert!(matches!(mcp_roots(&roots, &[]), Err(CliError::Usage(_))));

        let roots = RootArgs { automation_read_root: vec![root.clone()], automation_write_root: vec![root] };
        let allowed = mcp_roots(&roots, &[server]).unwrap();
        assert_eq!(allowed.allowed_servers(), ["wss://figcraft.example.com:443/"]);

        let with_key = "wss://figcraft.example.com/?key=secret".to_string();
        assert!(matches!(mcp_roots(&roots, &[with_key]), Err(CliError::Usage(message)) if !message.contains("secret")));
        let _ = std::fs::remove_dir_all(path);
    }
}
