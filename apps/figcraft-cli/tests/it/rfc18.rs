//! RFC-0018 rule 2.7, in-process through `run`: help, versions, usage errors with exit 2 on stderr,
//! the files a command would replace, and the environment variables its flags declare.

use std::ffi::OsString;
use std::process::{Command, Stdio};

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

fn invoke<I, T>(args: I) -> Outcome
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = figcraft_cli::run(args, &mut out, &mut err);
    Outcome { code, out: String::from_utf8_lossy(&out).into_owned(), err: String::from_utf8_lossy(&err).into_owned() }
}

fn workdir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-cli-rfc18-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn usage_error(args: &[&str]) -> String {
    let got = invoke(args.iter().copied());
    assert_eq!(got.code, 2, "{args:?}: {}", got.err);
    assert_eq!(got.out, "", "{args:?} wrote to stdout");
    assert!(got.err.starts_with("error: "), "{args:?}: {}", got.err);
    got.err
}

const SUBCOMMANDS: [&[&str]; 10] = [
    &["info"],
    &["export"],
    &["convert"],
    &["render"],
    &["run"],
    &["commands"],
    &["mcp"],
    &["plugin", "publish"],
    &["connect", "publish"],
    &["perf"],
];

#[test]
fn every_subcommand_takes_help_and_the_version() {
    let top = invoke(["--version"]);
    assert_eq!((top.code, top.err.as_str()), (0, ""));
    let version = top.out.strip_prefix("figcraft-cli ").unwrap().trim_end().to_string();
    for sub in SUBCOMMANDS {
        for flag in ["--help", "-h"] {
            let got = invoke(sub.iter().copied().chain([flag]));
            assert_eq!((got.code, got.err.as_str()), (0, ""), "{sub:?} {flag}");
            assert!(got.out.contains(&format!("Usage: figcraft-cli {}", sub.join(" "))), "{sub:?}: {}", got.out);
        }
        for flag in ["--version", "-V"] {
            let got = invoke(sub.iter().copied().chain([flag]));
            assert_eq!((got.code, got.err.as_str()), (0, ""), "{sub:?} {flag}");
            assert_eq!(
                got.out,
                format!("{} {version}\n", ["figcraft-cli"].iter().chain(sub.iter()).copied().collect::<Vec<_>>().join("-")),
                "{sub:?}"
            );
        }
    }
    usage_error(&["version"]);
}

#[test]
fn no_arguments_and_unknown_flags_are_usage_errors() {
    let got = invoke(Vec::<OsString>::new());
    assert_eq!((got.code, got.out.as_str()), (2, ""));
    assert!(got.err.contains("Usage: figcraft-cli"), "{}", got.err);
    for sub in SUBCOMMANDS {
        let args: Vec<&str> = sub.iter().copied().chain(["--fromat"]).collect();
        assert!(usage_error(&args).contains("--fromat"), "{sub:?}");
    }
    usage_error(&["--fromat"]);
}

#[test]
fn a_flag_given_twice_and_bad_values_are_refused() {
    usage_error(&["info", "x.figcraft", "--json", "--json"]);
    usage_error(&["render", "x.figcraft", "-o", "a.png", "--scale", "0"]);
    usage_error(&["export", "x.figcraft", "-o", "out", "--format", "bmp"]);
    usage_error(&["mcp", "--attach", "nope"]);
    usage_error(&["run", "s.json", "--in-place"]);
}

#[test]
fn commands_lists_in_json_and_as_text() {
    let json = invoke(["commands", "--json", "--filter", "layer"]);
    assert_eq!((json.code, json.err.as_str()), (0, ""));
    assert!(serde_json::from_str::<serde_json::Value>(&json.out).unwrap().as_array().is_some_and(|l| !l.is_empty()));
    let text = invoke(["commands", "--filter", "layer"]);
    assert_eq!(text.code, 0);
    assert!(text.out.contains("  "), "{}", text.out);
}

/// #3951: agents read the list whole, so it starts short, explains one command by id, and keeps
/// the full list behind `--all` and `--json`.
#[test]
fn commands_start_short_and_explain_ids() {
    let two = invoke(["commands", "node.create", "node.set"]);
    assert_eq!((two.code, two.err.as_str()), (0, ""));
    let ids: Vec<&str> = two.out.lines().filter(|l| !l.starts_with(' ')).map(|l| l.split(['*', ' ']).next().unwrap()).collect();
    assert_eq!(ids, ["node.create", "node.set"], "{}", two.out);
    let unknown = invoke(["commands", "node.create", "node.crate"]);
    assert_eq!((unknown.code, unknown.out.as_str()), (1, ""));
    assert!(unknown.err.starts_with("error: ") && unknown.err.contains("did you mean `node.create`"), "{}", unknown.err);

    let all = invoke(["commands", "--all"]);
    let overview = invoke(["commands"]);
    assert_eq!(overview.code, 0);
    assert!(overview.out.len() < 20_000 && all.out.len() > 5 * overview.out.len(), "{} vs {}", overview.out.len(), all.out.len());
    assert!(overview.out.lines().any(|l| l.starts_with("node: ") && l.contains("create")), "{}", overview.out);
    // A label that says more than its id stays; one that only restates it goes.
    assert!(overview.out.lines().any(|l| l.starts_with("select: ") && l.contains("next (Select next sibling)")), "{}", overview.out);
    assert!(overview.out.lines().any(|l| l.starts_with("layout: ") && l.contains("add (Add auto layout)")), "{}", overview.out);
    assert!(overview.out.lines().any(|l| l.starts_with("branch: ") && l.contains("merge,")), "{}", overview.out);

    let filtered = invoke(["commands", "--filter", "variable"]);
    assert_eq!(filtered.code, 0);
    assert!(filtered.out.len() < 5_000 && filtered.out.contains("figcraft-cli commands ID"), "{}", filtered.out);
    // Ids and labels come first: a label match is listed, a match only in the parameters is not.
    let listed = |id: &str| filtered.out.lines().any(|l| l.split_whitespace().next() == Some(id));
    assert!(listed("text.setVariations") && !listed("node.set"), "{}", filtered.out);
    // A few matches show their parameters; a text only the parameters hold still finds them.
    let few = invoke(["commands", "--filter", "shape.rectangle"]);
    assert!(few.out.starts_with("shape.rectangle") && few.out.contains("\n    {"), "{}", few.out);
    let in_params = invoke(["commands", "--filter", "absoluteRotation"]);
    assert!(in_params.out.contains("node.set"), "{}", in_params.out);
}

#[test]
fn a_failed_command_exits_1_and_a_closed_stdout_is_not_an_error() {
    let got = invoke(["info", "missing.figcraft"]);
    assert_eq!((got.code, got.out.as_str()), (1, ""));
    assert!(got.err.starts_with("error: "), "{}", got.err);
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut err = Vec::new();
    assert_eq!(figcraft_cli::run(["commands"], &mut Closed, &mut err), 0);
    assert!(err.is_empty());
}

#[test]
fn an_output_that_would_replace_an_input_is_refused_without_in_place() {
    let dir = workdir("replace");
    let a = dir.join("a.figcraft");
    let a = a.to_str().unwrap();
    let first = invoke(["convert", "-", "-"]);
    assert_eq!(first.code, 1, "{}", first.err); // a missing input is a failure, not a usage error
    // Make a real document: a script into a new file.
    let script = dir.join("s.json");
    std::fs::write(&script, r#"[{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10, "name": "F"}}]"#).unwrap();
    let made = invoke(["run", script.to_str().unwrap(), "--out", a]);
    assert_eq!(made.code, 0, "{}", made.err);
    let before = std::fs::read(a).unwrap();
    let dotted = dir.join(".").join("a.figcraft");
    for args in [
        vec!["convert", a, a],
        vec!["convert", a, dotted.to_str().unwrap()],
        vec!["run", script.to_str().unwrap(), "--in", a, "--out", a],
        vec!["export", a, "-o", a],
        vec!["render", a, "-o", a],
    ] {
        let message = usage_error(&args);
        assert!(message.contains("would replace"), "{args:?}: {message}");
    }
    assert_eq!(std::fs::read(a).unwrap(), before, "a refused command changes nothing");
    let other = dir.join("b.figcraft");
    let other = other.to_str().unwrap();
    assert!(usage_error(&["convert", a, other, "--in-place"]).contains("--in-place"));
    assert!(usage_error(&["run", script.to_str().unwrap(), "--in", a, "--out", other, "--in-place"]).contains("--in-place"));
    let got = invoke(["run", script.to_str().unwrap(), "--in", a, "--out", a, "--in-place"]);
    assert_eq!(got.code, 0, "{}", got.err);
    let got = invoke(["convert", a, a, "--in-place"]);
    assert_eq!(got.code, 0, "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

fn binary() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_figcraft-cli"));
    command.env_remove("FIGCRAFT_NO_SYSTEM_FONTS").env_remove("FIGCRAFT_SERVER_KEY");
    command
}

#[test]
fn the_variables_are_declared_on_their_flags() {
    // The font variable takes the usual boolean spellings, and an empty one is unset.
    for (value, code) in [("1", 0), ("true", 0), ("0", 0), ("", 0), ("maybe", 2)] {
        let output =
            binary().args(["commands", "--filter", "layer.add"]).env("FIGCRAFT_NO_SYSTEM_FONTS", value).stdin(Stdio::null()).output().unwrap();
        assert_eq!(output.status.code(), Some(code), "{value:?}: {}", String::from_utf8_lossy(&output.stderr));
    }
    // The server key's value is never printed in help; an unreachable server reports itself, not the key.
    let secret = "do-not-print-this-key-0123456789";
    let help = binary().args(["plugin", "publish", "--help"]).env("FIGCRAFT_SERVER_KEY", secret).output().unwrap();
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    assert!(help.contains("FIGCRAFT_SERVER_KEY") && !help.contains(secret), "{help}");
    let dir = workdir("key");
    let failed =
        binary().args(["plugin", "publish"]).arg(&dir).args(["--server", "ws://127.0.0.1:9/"]).env("FIGCRAFT_SERVER_KEY", secret).output().unwrap();
    assert_eq!(failed.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&failed.stderr).contains(secret), "{}", String::from_utf8_lossy(&failed.stderr));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_file_name_that_is_not_valid_unicode_is_a_usage_error() {
    use std::os::unix::ffi::OsStringExt;
    let got = invoke([OsString::from("info"), OsString::from_vec(b"caf\xe9.figcraft".to_vec())]);
    assert_eq!((got.code, got.out.as_str()), (2, ""));
    assert!(got.err.starts_with("error: "), "{}", got.err);
}

#[test]
fn perf_prints_its_tables_on_stdout_and_its_progress_on_stderr() {
    let got = invoke(["perf", "--no-system-fonts", "--layers", "10", "--instances", "5"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(got.out.starts_with("figcraft perf ("), "{}", got.out);
    assert!(got.out.contains("| operation") && got.out.contains("10 layers") && got.out.contains("5 inst."), "{}", got.out);
    assert!(got.err.contains("measuring 10 layers") && got.err.contains("measuring components with 5 instances"), "{}", got.err);
    // `--instances 0` leaves the components table out.
    let got = invoke(["perf", "--no-system-fonts", "--layers", "10", "--instances", "0"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(!got.out.contains("inst."), "{}", got.out);
}

#[test]
fn a_server_key_flag_and_an_unreachable_app_fail_with_exit_1_and_a_message() {
    let dir = workdir("publish");
    let missing = dir.join("no-such-plugin");
    let got = invoke(["plugin", "publish", missing.to_str().unwrap(), "--server", "ws://127.0.0.1:1/", "--key", "secret-key"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.starts_with("error: "), "{}", got.err);
    assert!(!got.err.contains("secret-key") && got.out.is_empty(), "{} {}", got.err, got.out);
    let got = invoke(["mcp", "--attach", "127.0.0.1:1"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("can't reach the FigCraft app at 127.0.0.1:1"), "{}", got.err);
    let _ = std::fs::remove_dir_all(dir);
}

/// `--strict` writes what leaves nothing out as without it, and refuses (exit 1, the reasons listed,
/// no file written or replaced) what would leave something out.
#[test]
fn strict_refuses_to_write_what_would_leave_content_out() {
    let dir = workdir("strict");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let frame = r#"{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10, "name": "F"}}"#;
    // The .fig format has no place for comments, so the writer reports one as left out.
    let comment = r#"{"command": "comment.add", "params": {"x": 5, "y": 5, "text": "Check"}}"#;
    let (clean, noted, script) = (path("clean.figcraft"), path("noted.figcraft"), path("s.json"));
    for (doc, steps) in [(&clean, format!("[{frame}]")), (&noted, format!("[{frame}, {comment}]"))] {
        std::fs::write(&script, steps).unwrap();
        let made = invoke(["run", script.as_str(), "--out", doc.as_str()]);
        assert_eq!(made.code, 0, "{}", made.err);
    }

    let fig = path("clean.fig");
    let got = invoke(["export", clean.as_str(), "-o", fig.as_str(), "--strict"]);
    assert_eq!((got.code, got.err.contains("note:")), (0, false), "{}", got.err);
    assert_eq!(invoke(["info", fig.as_str()]).code, 0, "the strict export reads back");
    let got = invoke(["convert", clean.as_str(), path("clean.penpot").as_str(), "--strict"]);
    assert_eq!(got.code, 0, "{}", got.err);

    let (absent, previous) = (path("absent.fig"), path("previous.fig"));
    std::fs::write(&previous, b"previous export").unwrap();
    for args in [
        vec!["export", noted.as_str(), "-o", absent.as_str(), "--strict"],
        vec!["export", noted.as_str(), "-o", previous.as_str(), "--strict"],
        vec!["convert", noted.as_str(), absent.as_str(), "--strict"],
        vec!["run", script.as_str(), "--in", clean.as_str(), "--out", previous.as_str(), "--strict"],
    ] {
        let got = invoke(args.iter().copied());
        assert_eq!(got.code, 1, "{args:?}: {}", got.err);
        assert!(
            got.err.starts_with("error: ") && got.err.contains("--strict") && got.err.contains("comments were left out"),
            "{args:?}: {}",
            got.err
        );
        assert!(!std::path::Path::new(&absent).exists(), "{args:?} wrote {absent}");
        assert_eq!(std::fs::read(&previous).unwrap(), b"previous export", "{args:?} replaced {previous}");
    }
    // Without --strict the same export writes the file and notes what it left out.
    let got = invoke(["export", noted.as_str(), "-o", absent.as_str()]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(got.err.contains("note: comments were left out") && std::path::Path::new(&absent).exists(), "{}", got.err);

    // A folder of drawables is written only when no file in it leaves anything out.
    let drawables = path("clean-drawables");
    let got = invoke(["export", clean.as_str(), "-o", drawables.as_str(), "--format", "xml", "--strict"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(std::path::Path::new(&drawables).join("F.xml").exists(), "{}", got.out);
    std::fs::write(
        &script,
        r##"[{"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 24, "height": 24, "name": "Dot", "props": {"fill": "#ff0000", "effects": [{"type": "dropShadow"}]}}}]"##,
    )
    .unwrap();
    let shadowed = path("shadowed.figcraft");
    assert_eq!(invoke(["run", script.as_str(), "--out", shadowed.as_str()]).code, 0);
    let folder = path("drawables");
    let got = invoke(["export", shadowed.as_str(), "-o", folder.as_str(), "--format", "xml", "--strict"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("drop shadows were left out") && !std::path::Path::new(&folder).exists(), "{}", got.err);

    // --vd-compat only matters for drawables.
    let got = invoke(["export", clean.as_str(), "-o", path("ignored.fig").as_str(), "--vd-compat", "ignore", "--strict"]);
    assert_eq!(got.code, 0, "{}", got.err);
    // Where nothing would be checked, --strict is a usage error.
    for args in [
        vec!["export", clean.as_str(), "-o", "x.png", "--strict"],
        vec!["export", clean.as_str(), "-o", "frames", "--strict"],
        vec!["export", shadowed.as_str(), "-o", "x.xml", "--vd-compat", "ignore", "--strict"],
        vec!["convert", clean.as_str(), "x.svg", "--strict"],
        vec!["run", script.as_str(), "--strict"],
    ] {
        assert!(usage_error(&args).contains("--strict"), "{args:?}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// `--layout android` writes a vector layer as a Vector Drawable: it notes what the drawable left
/// out, `--strict` holds it to that, and `--no-vector-drawables` writes the PNGs instead.
#[test]
fn an_android_layout_reports_its_drawables_and_takes_strict() {
    let dir = workdir("android-layout");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let script = path("s.json");
    std::fs::write(
        &script,
        r##"[{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 24, "height": 24, "name": "Icon"}},
            {"command": "shape.star", "params": {"x": 2, "y": 2, "width": 20, "height": 20, "name": "Star\n\u001b[2J", "parent": 2, "props": {"effects": [{"type": "dropShadow"}]}}}]"##,
    )
    .unwrap();
    let doc = path("icon.figcraft");
    let made = invoke(["run", script.as_str(), "--out", doc.as_str()]);
    assert_eq!(made.code, 0, "{}", made.err);

    let res = path("res");
    let got = invoke(["export", doc.as_str(), "-o", res.as_str(), "--layout", "android"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(got.err.contains("note: drop shadows were left out"), "{}", got.err);
    assert!(got.err.contains(r"Star\n\u{1b}[2J") && !got.err.contains('\x1b'), "{}", got.err);
    assert!(dir.join("res/drawable/icon.xml").is_file() && got.out.lines().count() == 1, "{}", got.out);
    // --vd-compat reaches the drawable: ignore drops without notes.
    let got = invoke(["export", doc.as_str(), "-o", res.as_str(), "--layout", "android", "--vd-compat", "ignore"]);
    assert_eq!((got.code, got.err.contains("note:")), (0, false), "{}", got.err);

    let strict = path("strict");
    let got = invoke(["export", doc.as_str(), "-o", strict.as_str(), "--layout", "android", "--strict"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("drop shadows were left out") && !std::path::Path::new(&strict).exists(), "{}", got.err);

    let pngs = path("pngs");
    let got = invoke(["export", doc.as_str(), "-o", pngs.as_str(), "--layout", "android", "--no-vector-drawables"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(dir.join("pngs/drawable-xxxhdpi/icon.png").is_file() && !dir.join("pngs/drawable").exists(), "{}", got.out);
    // Switching that folder to the drawable would leave the PNGs, which Android could keep using:
    // refused, writing nothing, unless --replace removes them.
    let got = invoke(["export", doc.as_str(), "-o", pngs.as_str(), "--layout", "android"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("drawable-mdpi/icon.png") && !dir.join("pngs/drawable").exists(), "{}", got.err);
    let got = invoke(["export", doc.as_str(), "-o", pngs.as_str(), "--layout", "android", "--replace"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(dir.join("pngs/drawable/icon.xml").is_file() && !dir.join("pngs/drawable-xxxhdpi/icon.png").exists());
    assert_eq!(got.out.lines().filter(|l| l.starts_with("removed ")).count(), 5, "{}", got.out);
    assert!(usage_error(&["export", doc.as_str(), "-o", "res", "--layout", "ios", "--replace"]).contains("android"));

    // PNGs report nothing, so --strict has nothing to check; the PNG switch is Android's alone.
    for args in [
        vec!["export", doc.as_str(), "-o", "res", "--layout", "ios", "--strict"],
        vec!["export", doc.as_str(), "-o", "res", "--layout", "android", "--no-vector-drawables", "--strict"],
        vec!["export", doc.as_str(), "-o", "res", "--layout", "android", "--vd-compat", "ignore", "--strict"],
    ] {
        assert!(usage_error(&args).contains("--strict"), "{args:?}");
    }
    assert!(usage_error(&["export", doc.as_str(), "-o", "res", "--layout", "flutter", "--no-vector-drawables"]).contains("android"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// `--strict` holds both video formats to the page's sound: an audio track left out (its file is
/// missing) fails the export before anything is written; without it the video is written with a note.
#[test]
fn strict_refuses_a_video_that_leaves_an_audio_track_out() {
    let dir = workdir("strict-video");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let mut s = figcraft_engine::Session::new();
    let id = s.execute("shape.rectangle", &serde_json::json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
    for (time, x) in [(0, 0), (200, 30)] {
        let key = serde_json::json!({"ids": [id], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0}}});
        s.execute("motion.keyframe", &key).unwrap();
    }
    s.execute("motion.timeline", &serde_json::json!({"duration": 200, "fps": 10})).unwrap();
    let mut doc = s.doc().unwrap().clone();
    let page = doc.first_page().unwrap();
    // A track whose sound file isn't in the document.
    let track = figcraft_doc::anim::motion::AudioTrack::new(0, "Beat", "missing", 200);
    figcraft_doc::anim::motion::audio_of_mut(doc.node_mut(page).unwrap()).unwrap().push(track);
    let file = path("beat.figcraft");
    figcraft_format::save_file(&doc, std::path::Path::new(&file), None).unwrap();
    for format in ["mp4", "webm"] {
        let out = path(&format!("clip.{format}"));
        let got = invoke(["export", file.as_str(), "-o", out.as_str(), "--strict"]);
        assert_eq!(got.code, 1, "{format}: {}", got.err);
        assert!(got.err.starts_with("error: ") && got.err.contains("Beat"), "{format}: {}", got.err);
        assert!(!std::path::Path::new(&out).exists(), "{format}: nothing written");
        let got = invoke(["export", file.as_str(), "-o", out.as_str()]);
        assert_eq!(got.code, 0, "{format}: {}", got.err);
        assert!(got.err.contains("note:") && got.err.contains("Beat") && std::path::Path::new(&out).exists(), "{format}: {}", got.err);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// #146: a board exports as a FigJam `.jam` by `--format jam` or the extension; a board object the
/// format doesn't map yet is noted, so `--strict` refuses it; a design file is refused.
#[test]
fn a_board_exports_as_a_jam() {
    let dir = workdir("jam");
    let path = |name: &str| dir.join(name).to_str().unwrap().to_string();
    let board = r#"{"command": "file.newBoard", "params": {"name": "Ideas"}}"#;
    let sticky = r#"{"command": "board.sticky", "params": {"x": 0, "y": 0, "text": "Idea", "author": "Ada"}}"#;
    let shape = r#"{"command": "board.shape", "params": {"shape": "diamond", "x": 300, "y": 0, "text": "Decide"}}"#;
    let code = r#"{"command": "board.codeBlock", "params": {"x": 0, "y": 400, "text": "let x = 1;"}}"#;
    let frame = r#"{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10, "name": "F"}}"#;
    let script = path("s.json");
    let (clean, coded, design) = (path("clean.figcraft"), path("coded.figcraft"), path("design.figcraft"));
    for (doc, steps) in
        [(&clean, format!("[{board}, {sticky}, {shape}]")), (&coded, format!("[{board}, {sticky}, {code}]")), (&design, format!("[{frame}]"))]
    {
        std::fs::write(&script, steps).unwrap();
        let made = invoke(["run", script.as_str(), "--out", doc.as_str()]);
        assert_eq!(made.code, 0, "{}", made.err);
    }

    let jam = path("clean.jam");
    let got = invoke(["export", clean.as_str(), "-o", jam.as_str(), "--strict"]);
    assert_eq!((got.code, got.err.contains("note:")), (0, false), "{}", got.err);
    assert!(std::fs::read(&jam).unwrap().starts_with(b"PK"), "a zip archive");
    assert_eq!(invoke(["info", jam.as_str()]).code, 0, "the .jam reads back");
    let named = path("named.out");
    assert_eq!(invoke(["export", clean.as_str(), "-o", named.as_str(), "--format", "jam"]).code, 0);

    let refused = path("coded.jam");
    let got = invoke(["export", coded.as_str(), "-o", refused.as_str(), "--strict"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("--strict") && got.err.contains("code block \"Code block\""), "{}", got.err);
    assert!(got.err.contains("was written as a plain frame"), "{}", got.err);
    assert!(!std::path::Path::new(&refused).exists());
    let got = invoke(["export", coded.as_str(), "-o", refused.as_str()]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(got.err.contains("note: code block \"Code block\" (layer "), "{}", got.err);

    let not_a_board = path("design.jam");
    let got = invoke(["export", design.as_str(), "-o", not_a_board.as_str()]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.contains("only a board exports as .jam"), "{}", got.err);
    assert!(!std::path::Path::new(&not_a_board).exists());
    std::fs::remove_dir_all(dir).unwrap();
}
