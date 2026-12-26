//! The binary end to end.

use std::io::Write;
use std::process::{Command, Stdio};

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_figcraft-cli"));
    // The ArtCraft Launcher's agents switch on this machine must not change what `mcp` does here,
    // nor agents allowed in this machine's FigCraft settings (set but empty: no settings folder).
    command.env("CRAFT_FLAGS", "-AI-MCP");
    command.env("FIGCRAFT_CONFIG_DIR", "");
    command
}

fn tmp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-cli-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Conversion and image commands must report the Penpot loader's notes too.
#[test]
fn penpot_import_notes_reach_convert_export_and_render() {
    use figcraft_doc::proto::{Action, Easing, Interaction, Transition, Trigger};
    use figcraft_doc::{Document, NodeKind};
    let d = tmp("penpot-notes");
    let mut doc = Document::new("Prototype");
    let page = doc.first_page().unwrap();
    let home = doc.create(page, NodeKind::Frame, "Home", 0.0, 0.0, 40.0, 40.0).unwrap();
    let dest = doc.create(page, NodeKind::Frame, "Next", 60.0, 0.0, 40.0, 40.0).unwrap();
    doc.node_mut(home).unwrap().interactions.push(Interaction {
        trigger: Trigger::OnClick,
        actions: vec![Action::Navigate { dest, preserve_scroll: false }],
        transition: Transition::Instant,
        duration_ms: 0,
        easing: Easing::Linear,
        delay_ms: 0,
        bound: Default::default(),
    });
    let input = d.join("source.penpot");
    std::fs::write(&input, figcraft_format::penpot::export(&doc).unwrap().0).unwrap();
    for (command, name) in [("convert", "out.figcraft"), ("export", "out.svg"), ("render", "out.png")] {
        let mut cmd = bin();
        cmd.arg(command).arg(&input);
        if command != "convert" {
            cmd.arg("-o");
        }
        let out = cmd.arg(d.join(name)).output().unwrap();
        let notes = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{command}: {notes}");
        assert!(notes.contains("note: Imported 1 Penpot prototype connection"), "{command}: {notes}");
    }
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn option_terminator_allows_dash_prefixed_filenames() {
    let dir = tmp("option-terminator");
    let doc = figcraft_doc::Document::new("Dash-prefixed file");
    let bytes = figcraft_format::save_bytes(&doc, None).unwrap();
    for name in ["--drawing.figcraft", "-h", "--json", "--no-system-fonts", "--"] {
        std::fs::write(dir.join(name), &bytes).unwrap();
        let output = bin().current_dir(&dir).args(["info", "--json", "--no-system-fonts", "--", name]).output().unwrap();
        assert!(output.status.success(), "{name}: {}", String::from_utf8_lossy(&output.stderr));
        let info: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(info["file"], name);
        assert_eq!(info["name"], "Dash-prefixed file");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn global_font_flag_respects_option_values() {
    // A value starting with `-` is written with `=` (RFC-0012).
    for filter in ["--filter=--", "--filter=--no-system-fonts"] {
        let output = bin().args(["commands", filter, "--no-system-fonts", "--json"]).output().unwrap();
        assert!(output.status.success(), "{filter}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap().is_array());
    }
}

#[test]
fn global_font_flag_can_precede_the_subcommand() {
    let output = bin().args(["--no-system-fonts", "commands", "--json"]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(!serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout).unwrap().is_empty());
}

#[test]
fn bad_arguments_exit_2_without_panicking() {
    for args in [
        &[][..],
        &["bogus"],
        &["export"],
        &["export", "x.figcraft"],
        &["info", "--nope"],
        &["render", "a", "-o"],
        &["perf", "--shapes", "lots"],
        &["mcp", "--attach", "notaport"],
        // An attached app confines itself: roots go to `figcraft --control`.
        &["mcp", "--attach", "7979", "--automation-read-root", "."],
        &["mcp", "--automation-write-root"],
        // `--when-closed` is about the open window: a headless or attached session has none.
        &["mcp", "--when-closed", "sometimes"],
        &["mcp", "--headless", "--when-closed", "error"],
        &["mcp", "--attach", "7979", "--when-closed", "launch"],
        &["convert", "a"],
    ] {
        let out = bin().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("Usage: figcraft-cli") || err.contains("try '--help'"), "{args:?}: {err}");
        assert!(!err.contains("panicked"));
    }
    let out = bin().args(["info", "/no/such/file.figcraft"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn post_parse_errors_escape_terminal_controls() {
    let missing = format!("__figcraft_missing_diagnostic_{}_\u{1b}[31m\n.figcraft", std::process::id());
    let failed = ["info", missing.as_str()];
    let usage = ["connect", "publish", "invalid-\u{1b}[31m\n.txt"];
    for (args, expected) in [(&failed[..], 1), (&usage[..], 2)] {
        let out = bin().arg("--no-system-fonts").args(args).output().unwrap();
        let error = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(expected), "{args:?}: {error:?}");
        assert!(error.starts_with("error: "), "{args:?}: {error:?}");
        assert!(!error.contains('\u{1b}'), "{args:?}: {error:?}");
        assert!(error.contains(r"\u{1b}[31m\n"), "{args:?}: {error:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

/// `--help` / `-h` after a subcommand prints that subcommand's help on stdout and exits 0, as it
/// does first (#1155), whatever else is on the line; nothing runs.
#[test]
fn help_after_a_subcommand_prints_the_usage() {
    for args in [
        &["--help"][..],
        &["-h"],
        &["help"],
        &["mcp", "--help"],
        &["mcp", "-h"],
        &["info", "--help"],
        &["export", "--help"],
        &["export", "x.figcraft", "-o", "out", "--help"],
        &["convert", "-h"],
        &["render", "--help"],
        &["run", "--help"],
        &["commands", "--help"],
        &["plugin", "publish", "--help"],
        &["perf", "--help"],
        &["mcp", "--attach", "notaport", "--help"],
        &["mcp", "--bogus", "--help"],
    ] {
        let out = bin().args(args).stdin(Stdio::null()).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("Usage: figcraft-cli"), "{args:?}: {text}");
        assert!(out.stderr.is_empty(), "{args:?}: nothing on stderr, got {}", String::from_utf8_lossy(&out.stderr));
    }
    // A value that happens to be `--help` is still a value, not a request for help.
    let out = bin().args(["commands", "--filter=--help"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("Usage:"), "--filter took `--help` as its text");
}

#[test]
fn run_export_info_convert() {
    let d = tmp("run");
    let script = d.join("s.jsonl");
    std::fs::write(&script, "{\"command\":\"frame.create\",\"params\":{\"x\":0,\"y\":0,\"width\":100,\"height\":50,\"name\":\"A\",\"props\":{\"fill\":\"#ff0000\"}}}\n{\"command\":\"frame.create\",\"params\":{\"x\":200,\"y\":0,\"width\":30,\"height\":30,\"name\":\"B\"}}\n").unwrap();
    let file = d.join("doc.figcraft");
    let out = bin().arg("run").arg(&script).arg("--out").arg(&file).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|l| l["ok"] == true));

    let info = bin().args(["info", "--json"]).arg(&file).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    assert_eq!(v["pages"][0]["frames"].as_array().unwrap().len(), 2);

    let dir = d.join("png");
    assert!(bin().arg("export").arg(&file).arg("-o").arg(&dir).args(["--scale", "2"]).status().unwrap().success());
    let a = std::fs::read(dir.join("A.png")).unwrap();
    assert_eq!(&a[16..24], &[0, 0, 0, 200, 0, 0, 0, 100]);
    assert!(dir.join("B.png").exists());

    let svg = d.join("b.svg");
    assert!(bin().arg("export").arg(&file).arg("-o").arg(&svg).args(["--node", "B"]).status().unwrap().success());
    assert!(std::fs::read_to_string(&svg).unwrap().contains("<svg"));

    let json = d.join("doc.json");
    assert!(bin().arg("convert").arg(&file).arg(&json).status().unwrap().success());
    let png = d.join("doc.png");
    assert!(bin().arg("convert").arg(&json).arg(&png).status().unwrap().success());
    assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));

    // A failing step: nonzero exit, error line printed.
    let bad = d.join("bad.json");
    std::fs::write(&bad, r#"[{"command":"select.all"},{"command":"nope"}]"#).unwrap();
    let out = bin().arg("run").arg(&bad).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("\"ok\":false"));
    std::fs::remove_dir_all(&d).ok();
}

/// `run --check` runs every step past a failure, lists each failure (equal ones together, those
/// that only refer to a failed step as such, malformed steps, a name used twice and every step of
/// a nested batch) and writes no file: not `--out`, nor what a step saves or exports into a new
/// folder. A write that would fail, under a file or under one an earlier step writes, still fails.
#[test]
fn run_check_lists_every_failure_and_writes_nothing() {
    use serde_json::{Value, json};
    let d = tmp("run-check");
    let (saved, layers, out) = (d.join("saved.figcraft"), d.join("new").join("layers"), d.join("out.figcraft"));
    let shot = d.join("shot.png");
    let script = d.join("s.json");
    let card = json!([{"$ref": "card"}]);
    let steps = json!([
        {"command": "frame.create", "as": "card", "params": {"x": 0, "y": 0, "width": 100, "height": 50}},
        {"command": "no.such", "as": "missing"},
        {"command": "node.set", "params": {"ids": card, "props": {"bogusProp": 1}}},
        {"command": "node.set", "params": {"ids": card, "props": {"opacity": "lots"}}},
        {"command": "node.set", "params": {"ids": card, "props": {"opacity": "lots"}}},
        {"command": "node.set", "params": {"ids": [{"$ref": "missing"}], "props": {"name": "x"}}},
        {"command": "file.saveAs", "params": {"path": saved}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": script.join("card.png")}},
        {"command": "export.add", "params": {"ids": card}},
        {"command": "file.exportLayers", "params": {"ids": card, "dir": layers}},
        {"command": "node.set", "params": {"ids": [{"$ref": "missing", "extra": 1}], "props": {"name": "x"}}},
        {"command": "command.batch", "params": {"onError": "continue", "commands": [{"command": "no.inner"}, {"command": "no.inner"}]}},
        {"command": "node.set", "params": []},
        {"command": "frame.create", "as": "card", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
        {"command": "no.other"},
        {"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
        {"command": "node.set", "params": {"ids": [{"$step": 13}], "props": {"name": "renamed"}}},
        {"command": "no.such", "params": {"ids": [{"$ref": "missing"}]}},
        {"command": "node.set", "params": {"ids": [{"$ref": "missing", "field": 17}], "props": {"name": "x"}}},
        {"command": "command.batch", "params": {"commands": [{"command": "no.abort"}, {"command": "no.abort"}]}},
        {"command": "command.batch", "params": {"onError": "continue", "commands": [{"params": {}}, {"command": "no.later"}]}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": shot}},
        {"command": "file.exportLayers", "params": {"ids": card, "dir": shot}},
        {"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}}
    ]);
    std::fs::write(&script, steps.to_string()).unwrap();
    let r = bin().args(["--no-system-fonts", "run"]).arg(&script).arg("--check").arg("--out").arg(&out).output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    let lines: Vec<Value> = String::from_utf8_lossy(&r.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 24, "a line for every step");
    let failed: Vec<&Value> = lines.iter().filter(|l| l["ok"] == false).map(|l| &l["step"]).collect();
    assert_eq!(failed, [1, 2, 3, 4, 5, 7, 10, 12, 13, 14, 16, 17, 18, 19, 20, 22], "{err}");
    assert_eq!(lines[5]["blockedBy"], 1);
    assert!(lines[10].get("blockedBy").is_none(), "a reference with a mistake of its own: {}", lines[10]);
    assert!(err.contains("step 2 (node.set)") && err.contains("bogusProp"), "{err}");
    assert!(err.contains("steps 3, 4 (node.set): invalid parameters for `node.set`: `opacity`"), "equal errors together: {err}");
    assert!(err.contains("step 5 (node.set): failed only because step 1 failed"), "{err}");
    assert!(err.contains("step 7 (file.export)") && err.contains("is a file, not a folder"), "{err}");
    assert!(err.contains("step 10 (node.set)") && err.contains("`extra`"), "{err}");
    assert!(err.contains("steps 11.0, 11.1 (no.inner): unknown command"), "a nested batch's failures: {err}");
    assert!(err.contains("step 12 (node.set): `params` must be an object"), "{err}");
    assert!(err.contains("step 13 (frame.create): `as` \"card\" is already step 0's name"), "{err}");
    assert!(err.contains("step 14 (no.other): unknown command"), "{err}");
    // A step whose name is taken neither runs nor gives later steps a result.
    assert_eq!(lines[16]["blockedBy"], 13, "{}", lines[16]);
    // Its own mistake is reported, not the failed step it refers to.
    assert!(lines[17].get("blockedBy").is_none() && lines[18].get("blockedBy").is_none(), "{} {}", lines[17], lines[18]);
    assert!(err.contains("steps 1, 17 (no.such): unknown command"), "{err}");
    assert!(err.contains("step 18 (node.set)") && err.contains("`field` must be a string"), "{err}");
    // Every step of a nested batch, also one that stops at its first failure or holds a malformed step.
    assert!(err.contains("steps 19.0, 19.1 (no.abort): unknown command"), "{err}");
    assert!(err.contains("step 20.0 (): ") && err.contains("step 0 has no `command`"), "{err}");
    assert!(err.contains("step 20.1 (no.later): unknown command"), "{err}");
    assert!(err.contains("step 22 (file.exportLayers)") && err.contains("is a file, not a folder"), "{err}");
    assert!(err.contains("check: 20 step(s) failed"), "{err}");
    assert!([15, 21, 23].iter().all(|i| lines[*i]["ok"] == true), "{lines:?}");
    assert!(!saved.exists() && !d.join("new").exists() && !out.exists() && !shot.exists(), "nothing written");
    std::fs::remove_dir_all(&d).ok();
}

/// `run --check` reports a step's own mistake even when it refers to a failed step (through `ids`
/// or `parent`); later steps read what earlier ones export or save, not what is on disk, but not
/// what a stand-in for a failed step exported; a file named in another case is the same file where
/// the folder ignores case; and on Windows a name Windows refuses fails. Nothing is written.
#[test]
fn run_check_reads_its_held_writes_and_reports_own_mistakes() {
    use serde_json::{Value, json};
    let d = tmp("run-check-held");
    let (stale, fresh, odd) = (d.join("stale.png"), d.join("fresh.png"), d.join("what?.png"));
    let (probe, saved, old) = (d.join("probe.png"), d.join("saved.figcraft"), d.join("old.figcraft"));
    std::fs::write(&stale, "not a picture").unwrap();
    // A file with other content where the check saves: a layer-less document.
    let old_script = d.join("old.json");
    std::fs::write(&old_script, r#"[{"command": "select.none"}]"#).unwrap();
    assert!(bin().args(["--no-system-fonts", "run"]).arg(&old_script).arg("--out").arg(&old).status().unwrap().success());
    let old_bytes = std::fs::read(&old).unwrap();
    let card = json!([{"$ref": "card"}]);
    let missing = json!([{"$ref": "missing"}]);
    let steps = json!([
        {"command": "frame.create", "as": "card", "params": {"x": 0, "y": 0, "width": 100, "height": 50}},
        {"command": "no.such", "as": "missing"},
        {"command": "node.set", "params": {"ids": missing, "props": {"opacity": "lots"}}},
        {"command": "node.set", "params": {"ids": missing, "props": {"name": "x"}}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": stale}},
        {"command": "image.place", "params": {"path": stale}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": fresh}},
        {"command": "image.place", "params": {"path": {"$step": 6, "field": "path"}}},
        {"command": "export.add", "params": {"ids": card}},
        {"command": "file.exportLayers", "params": {"ids": card, "dir": d.join("FRESH.PNG")}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": odd}},
        {"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10, "parent": {"$ref": "missing"}, "props": {"opacity": "lots"}}},
        {"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10, "parent": {"$ref": "missing"}, "props": {"opacity": 0.5}}},
        {"command": "file.export", "params": {"ids": missing, "format": "png", "path": probe}},
        {"command": "image.place", "params": {"path": probe}},
        {"command": "file.export", "params": {"ids": card, "format": "png", "path": "NUL.png"}},
        {"command": "file.saveAs", "params": {"path": saved}},
        {"command": "file.revert"},
        {"command": "file.saveAs", "params": {"path": old}},
        {"command": "file.revert"},
        {"command": "node.set", "params": {"ids": card, "props": {"name": "still here"}}},
        {"command": "command.batch", "params": {"onError": null, "commands": [{"command": "select.none"}]}}
    ]);
    let script = d.join("s.json");
    std::fs::write(&script, steps.to_string()).unwrap();
    let ignores_case = d.join("S.JSON").exists();
    let r = bin().current_dir(&d).args(["--no-system-fonts", "run"]).arg(&script).arg("--check").output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    let lines: Vec<Value> = String::from_utf8_lossy(&r.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let failed: Vec<&Value> = lines.iter().filter(|l| l["ok"] == false).map(|l| &l["step"]).collect();
    let mut expected = vec![1, 2, 3];
    expected.extend(ignores_case.then_some(9));
    expected.extend(cfg!(windows).then_some(10));
    expected.extend([11, 12, 13, 14]);
    expected.extend(cfg!(windows).then_some(15));
    assert_eq!(failed, expected, "{err}");
    assert!(lines[11].get("blockedBy").is_none() && err.contains("step 11 (shape.rectangle)") && err.contains("`opacity`"), "{err}");
    assert_eq!((&lines[12]["blockedBy"], &lines[13]["blockedBy"]), (&json!(1), &json!(1)), "{} {}", lines[12], lines[13]);
    assert!(lines[2].get("blockedBy").is_none() && err.contains("step 2 (node.set)") && err.contains("`opacity`"), "{err}");
    assert_eq!(lines[3]["blockedBy"], 1, "{}", lines[3]);
    if ignores_case {
        assert!(err.contains("step 9 (file.exportLayers)") && err.contains("is a file, not a folder"), "{err}");
    }
    if cfg!(windows) {
        assert!(err.contains("step 10 (file.export)") && err.contains("'?'"), "{err}");
        assert!(err.contains("step 15 (file.export)") && err.contains("NUL.png is a name kept for a device"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(&stale).unwrap(), "not a picture", "the stale file is left as it was");
    assert_eq!(std::fs::read(&old).unwrap(), old_bytes, "the file saved over is left as it was");
    assert!(!fresh.exists() && !odd.exists() && !probe.exists() && !saved.exists(), "nothing written");
    std::fs::remove_dir_all(&d).ok();
}

/// `run --check` fails an export to a folder below a file, as the export would, and leaves the file.
#[test]
fn run_check_fails_an_export_below_a_file() {
    use serde_json::json;
    let d = tmp("run-check-below-file");
    let file = d.join("existing");
    std::fs::write(&file, "kept").unwrap();
    let steps = json!([
        {"command": "frame.create", "as": "card", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
        {"command": "file.export", "params": {"ids": [{"$ref": "card"}], "format": "png", "path": file.join("sub").join("out.png")}}
    ]);
    let script = d.join("s.json");
    std::fs::write(&script, steps.to_string()).unwrap();
    let r = bin().args(["--no-system-fonts", "run"]).arg(&script).arg("--check").output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    assert!(err.contains("step 1 (file.export)") && err.contains("existing"), "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "kept", "the file is left as it was");
    std::fs::remove_dir_all(&d).ok();
}

/// `run --check` checks every step of a nested batch that stops at its first failure, and what a
/// step after that failure exports is read inside the batch but gone after it, as it never runs.
#[test]
fn run_check_drops_what_an_aborted_batch_would_have_written() {
    use serde_json::{Value, json};
    let d = tmp("run-check-abort");
    let png = d.join("late.png");
    let steps = json!([
        {"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
        {"command": "command.batch", "params": {"commands": [
            {"command": "no.such"},
            {"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
            {"command": "file.export", "params": {"ids": [{"$step": 1}], "format": "png", "path": png}},
            {"command": "image.place", "params": {"path": png}},
            {"command": "no.later"}
        ]}},
        {"command": "image.place", "params": {"path": png}}
    ]);
    let script = d.join("s.json");
    std::fs::write(&script, steps.to_string()).unwrap();
    let r = bin().args(["--no-system-fonts", "run"]).arg(&script).arg("--check").output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    let lines: Vec<Value> = String::from_utf8_lossy(&r.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    // The steps after the failure are checked, and the placement reads the export before it.
    assert!(err.contains("step 1.0 (no.such)") && err.contains("step 1.4 (no.later)"), "{err}");
    assert!(!err.contains("step 1.2") && !err.contains("step 1.3"), "{err}");
    assert!(err.contains("step 2 (image.place)"), "the export never happened: {err}");
    assert!(lines[0]["ok"] == true && lines[1]["ok"] == false && lines[2]["ok"] == false, "{lines:?}");
    assert!(!png.exists(), "nothing written");
    std::fs::remove_dir_all(&d).ok();
}

/// `run --check` reads a nested batch's steps as the batch does: one with a step it can't read
/// runs none of them, also with `"onError": "continue"`, so later steps get nothing from it, and
/// one whose steps it reads (`params` that aren't an object included) checks as it runs.
#[test]
fn run_check_reads_nested_steps_as_the_batch_does() {
    use serde_json::{Value, json};
    let d = tmp("run-check-nested-read");
    let png = d.join("made.png");
    let steps = json!([
        {"command": "command.batch", "params": {"onError": "continue", "commands": [
            {"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}},
            {"params": {}},
            {"command": "file.export", "params": {"ids": [{"$step": 0}], "format": "png", "path": png}}
        ]}},
        {"command": "node.set", "params": {"ids": [{"$step": 0, "field": "0/result/id"}], "props": {"name": "x"}}},
        {"command": "image.place", "params": {"path": png}},
        {"command": "command.batch", "params": {"commands": [{"command": "select.none", "params": []}]}}
    ]);
    let script = d.join("s.json");
    std::fs::write(&script, steps.to_string()).unwrap();
    let r = bin().args(["--no-system-fonts", "run"]).arg(&script).arg("--check").output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    let lines: Vec<Value> = String::from_utf8_lossy(&r.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(err.contains("step 0.1 ()") && err.contains("has no `command`"), "{err}");
    assert_eq!(lines[0]["ok"], false, "the batch runs none of its steps: {}", lines[0]);
    assert_eq!(lines[1]["blockedBy"], 0, "{}", lines[1]);
    assert!(err.contains("step 2 (image.place)"), "the batch's export never happens: {err}");
    assert_eq!(lines[3]["ok"], true, "{err}");
    assert!(!png.exists(), "nothing written");
    std::fs::remove_dir_all(&d).ok();
}

/// On Linux and the BSDs, `run --check` of an image handed to PhotoCraft leaves the folder it would
/// write to as it was: neither made nor given other permissions.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn run_check_leaves_the_image_edit_folder_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let d = tmp("run-check-image-edit");
    let png = d.join("pic.png");
    let make = d.join("make.json");
    let frame = r#"{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}}"#;
    let export = serde_json::json!({"command": "file.export", "params": {"ids": [{"$step": 0}], "format": "png", "path": png}});
    std::fs::write(&make, format!("[{frame}, {export}]")).unwrap();
    assert!(bin().args(["--no-system-fonts", "run"]).arg(&make).status().unwrap().success());
    let script = d.join("s.json");
    let steps = serde_json::json!([
        {"command": "image.place", "params": {"path": png}},
        {"command": "image.editInPhotoCraft", "params": {"ids": [{"$step": 0}]}}
    ]);
    std::fs::write(&script, steps.to_string()).unwrap();
    let (absent, present) = (d.join("absent"), d.join("present"));
    std::fs::create_dir_all(present.join("FigCraft image edits")).unwrap();
    let edits = present.join("FigCraft image edits");
    std::fs::set_permissions(&edits, std::fs::Permissions::from_mode(0o755)).unwrap();
    for runtime in [&absent, &present] {
        let r = bin().env("XDG_RUNTIME_DIR", runtime).args(["--no-system-fonts", "run"]).arg(&script).arg("--check").output().unwrap();
        assert_eq!(r.status.code(), Some(0), "{}", String::from_utf8_lossy(&r.stderr));
    }
    assert!(!absent.exists(), "no folder was made");
    assert_eq!(std::fs::metadata(&edits).unwrap().permissions().mode() & 0o777, 0o755, "its permissions are as they were");
    assert_eq!(std::fs::read_dir(&edits).unwrap().count(), 0, "nothing written");
    std::fs::remove_dir_all(&d).ok();
}

/// `run -` reads the script, JSON or JSON lines, from standard input.
#[test]
fn run_reads_the_script_from_standard_input() {
    let step = r#"{"command": "frame.create", "params": {"x": 0, "y": 0, "width": 10, "height": 10}}"#;
    for (script, steps) in [(format!("[{step}, {step}]"), 2), (format!("{step}\n{step}\n{step}\n"), 3)] {
        let mut child =
            bin().args(["--no-system-fonts", "run", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        let r = child.wait_with_output().unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        assert_eq!(String::from_utf8_lossy(&r.stdout).lines().count(), steps, "{script}");
    }
    // A check goes on past a line that isn't JSON, which keeps its place.
    let mut child =
        bin().args(["--no-system-fonts", "run", "-", "--check"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"{\"command\": \"no.first\"}\n{broken}\n{\"command\": \"no.last\"}\n").unwrap();
    let r = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1), "{err}");
    assert_eq!(String::from_utf8_lossy(&r.stdout).lines().count(), 3, "{err}");
    assert!(err.contains("step 0 (no.first)") && err.contains("step 1 (): line 2:") && err.contains("step 2 (no.last)"), "{err}");
}

/// `export` into a folder names the files as the app's export does (#1154): brackets, `+`, `&`,
/// `%`, `#` and commas stay, what file systems refuse becomes `_`.
#[test]
fn export_file_names_keep_what_the_app_keeps() {
    let d = tmp("names");
    let script = d.join("s.json");
    let names = ["Homepage - desktop (live + verbeteringen)", "Q&A, 50% #1 [v2]", "a:b*c?d|e"];
    let steps: Vec<serde_json::Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| serde_json::json!({"command": "frame.create", "params": {"x": i * 200, "y": 0, "width": 20, "height": 20, "name": n}}))
        .collect();
    std::fs::write(&script, serde_json::to_string(&steps).unwrap()).unwrap();
    let file = d.join("doc.figcraft");
    assert!(bin().arg("run").arg(&script).arg("--out").arg(&file).output().unwrap().status.success());
    let dir = d.join("out");
    let out = bin().arg("export").arg(&file).arg("-o").arg(&dir).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    for want in ["Homepage - desktop (live + verbeteringen).png", "Q&A, 50% #1 [v2].png", "a_b_c_d_e.png"] {
        assert!(dir.join(want).is_file(), "{want} in {:?}", std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    }
    std::fs::remove_dir_all(&d).ok();
}

/// `export --layout` writes the folders an app project reads (#1689), and only into a folder.
#[test]
fn export_layout_writes_an_app_projects_folders() {
    let d = tmp("layout");
    let script = d.join("s.json");
    std::fs::write(&script, r#"[{"command":"frame.create","params":{"x":0,"y":0,"width":24,"height":24,"name":"Home Icon"}}]"#).unwrap();
    let file = d.join("doc.figcraft");
    assert!(bin().arg("run").arg(&script).arg("--out").arg(&file).output().unwrap().status.success());
    let dir = d.join("res");
    let out = bin().arg("export").arg(&file).arg("-o").arg(&dir).args(["--layout", "android"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let densities = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"];
    for density in densities {
        let png = dir.join(format!("drawable-{density}")).join("home_icon.png");
        assert!(png.is_file(), "{png:?}");
    }
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), densities.len(), "one line per file written");
    for one in ["icon.png", "icons.fig", "icons.penpot"] {
        let r = bin().arg("export").arg(&file).arg("-o").arg(d.join(one)).args(["--layout", "ios"]).output().unwrap();
        assert!(!r.status.success() && !d.join(one).exists(), "{one} is no folder for an image set");
    }
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn run_takes_the_documented_gradient_shorthand() {
    // #252: only MCP used to accept it; `run` said "`fills` must be paints or colours".
    let d = tmp("gradient");
    let script = d.join("s.json");
    std::fs::write(
        &script,
        r##"[{"command":"shape.rectangle","params":{"x":0,"y":0,"width":200,"height":100}},
            {"command":"node.set","params":{"ids":[2],"fills":[{"type":"linearGradient","stops":["#ff0000","#0000ff"],"from":[0,0.5],"to":[1,0.5]}]}}]"##,
    )
    .unwrap();
    let file = d.join("g.figcraft");
    let out = bin().arg("run").arg(&script).arg("--out").arg(&file).output().unwrap();
    assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let json = d.join("g.json");
    assert!(bin().arg("convert").arg(&file).arg(&json).status().unwrap().success());
    let doc = std::fs::read_to_string(&json).unwrap();
    assert!(doc.contains("\"kind\":\"linear\"") || doc.contains("\"kind\": \"linear\""), "{doc}");
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn mcp_over_stdio() {
    let d = tmp("mcp-over-stdio");
    let mut child = bin()
        .arg("mcp")
        .arg("--automation-read-root")
        .arg(&d)
        .arg("--automation-write-root")
        .arg(&d)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
        writeln!(stdin, "garbage").unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"create_node","arguments":{{"type":"ellipse"}}}}}}"#)
            .unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert_eq!(lines[2]["result"]["isError"], false);
    let _ = std::fs::remove_dir_all(d);
}

// Without the suite's AI-MCP flag, agents turned on in FigCraft's Preferences › AI agents let
// `mcp` serve the open window's route, which finds the window through its connection file, instead
// of a headless session; either way it needs both roots (rule 18).
#[test]
fn mcp_takes_the_window_route_once_agents_are_allowed_in_the_app() {
    let d = tmp("mcp-window-route");
    let _ = std::fs::remove_file(d.join("state.json"));
    for sub in ["in", "out"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    let (read, write) = (d.join("in"), d.join("out"));
    let serve = |d: &std::path::Path, roots: bool| {
        let mut command = bin();
        command.env("FIGCRAFT_CONFIG_DIR", d).args(["mcp", "--when-closed", "error"]);
        if roots {
            command.arg("--automation-read-root").arg(&read).arg("--automation-write-root").arg(&write);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        // A refused start may exit before reading: the write can then fail with a broken pipe.
        let written = writeln!(
            child.stdin.as_mut().unwrap(),
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#
        );
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        if out.status.success() {
            written.unwrap();
        }
        out
    };
    let window_route = |out: &std::process::Output| {
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{stderr}");
        stderr.contains("open FigCraft window")
    };
    assert!(!window_route(&serve(&d, true)), "nothing allowed: a headless session");
    std::fs::write(d.join("state.json"), r#"{"prefs":{"agents":{"controlPort":7979}}}"#).unwrap();
    assert!(!window_route(&serve(&d, true)), "a saved Control Port alone is no consent");

    std::fs::write(d.join("state.json"), r#"{"prefs":{"connectAgents":true}}"#).unwrap();
    assert!(window_route(&serve(&d, true)), "allowed: the window's route");
    assert_eq!(serve(&d, false).status.code(), Some(2), "allowed or not, mcp needs both roots");

    std::fs::write(d.join("state.json"), r#"{"prefs":{"connectAgents":false,"agents":{"controlPort":7979}}}"#).unwrap();
    assert!(!window_route(&serve(&d, true)), "turned off again: headless, whatever the port");
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn mcp_over_stdio_confined_to_automation_roots() {
    let d = tmp("roots");
    for sub in ["in", "out", "outside"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    let p = |rel: &str| d.join(rel).to_string_lossy().into_owned();
    for args in [
        vec!["mcp".to_owned()],
        vec!["mcp".to_owned(), "--automation-read-root".to_owned(), p("in")],
        vec!["mcp".to_owned(), "--automation-write-root".to_owned(), p("out")],
    ] {
        let out = bin().args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("requires both --automation-read-root and --automation-write-root"));
    }

    // Both roots are required; a root that isn't a folder stops the server before it serves.
    let out = bin().args(["mcp", "--automation-read-root", &p("missing"), "--automation-write-root", &p("out")]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--automation-read-root"));
    let mut child = bin()
        .args(["mcp", "--automation-read-root", &p("in"), "--automation-write-root", &p("out")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        let call = |id: u32, tool: &str, args: serde_json::Value| {
            serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()
        };
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#).unwrap();
        writeln!(stdin, "{}", call(2, "create_node", serde_json::json!({"type": "ellipse"}))).unwrap();
        writeln!(stdin, "{}", call(3, "save_file", serde_json::json!({"path": p("outside/a.figcraft")}))).unwrap();
        writeln!(stdin, "{}", call(4, "save_file", serde_json::json!({"path": p("out/a.figcraft")}))).unwrap();
        writeln!(stdin, "{}", call(5, "open_file", serde_json::json!({"path": p("outside/a.figcraft")}))).unwrap();
        writeln!(stdin, "{}", call(6, "open_file", serde_json::json!({"path": p("out/a.figcraft")}))).unwrap();
    }
    drop(child.stdin.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 6);
    assert!(lines[0]["result"]["instructions"].as_str().unwrap().contains("only these folders may be read"));
    let error = |i: usize| lines[i]["result"]["isError"] == true;
    assert!(!error(1) && error(2) && !error(3) && error(4) && !error(5), "{lines:?}");
    assert!(lines[2]["result"]["content"][0]["text"].as_str().unwrap().contains("automation path rejected"));
    assert!(d.join("out/a.figcraft").is_file() && !d.join("outside/a.figcraft").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn commands_json_lists_everything() {
    let out = bin().args(["commands", "--json"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v.as_array().unwrap().len() > 200);
}

/// The automation roots confine the file subcommands too, not just `mcp` (#833): a read outside a
/// root, and a write outside a write root, are refused and leave no file behind. Without the flags
/// the same commands behave as they always did.
#[test]
fn file_subcommands_are_confined_to_automation_roots() {
    let d = tmp("file-roots");
    let _ = std::fs::remove_dir_all(&d);
    for sub in ["in", "out"] {
        std::fs::create_dir_all(d.join(sub)).unwrap();
    }
    let p = |rel: &str| d.join(rel).to_string_lossy().into_owned();
    let out_of = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).into_owned();

    // A document to work on, made unconfined.
    std::fs::write(d.join("in/make.json"), br#"[{"command":"shape.rectangle","params":{"x":0,"y":0,"width":40,"height":20}}]"#).unwrap();
    let made = bin().args(["run", &p("in/make.json"), "--out", &p("in/doc.figcraft")]).output().unwrap();
    assert!(made.status.success(), "{}", out_of(&made));

    // Inside the roots: renders as usual.
    let ok = bin()
        .args(["render", &p("in/doc.figcraft"), "-o", &p("out/ok.png"), "--automation-read-root", &p("in"), "--automation-write-root", &p("out")])
        .output()
        .unwrap();
    assert!(ok.status.success(), "{}", out_of(&ok));
    assert!(d.join("out/ok.png").is_file());

    // A write outside the write root is refused, and nothing is written.
    let escaped = d.join("escaped.png");
    let refused = bin()
        .args([
            "render",
            &p("in/doc.figcraft"),
            "-o",
            &escaped.to_string_lossy(),
            "--automation-read-root",
            &p("in"),
            "--automation-write-root",
            &p("out"),
        ])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(out_of(&refused).contains("may be written"), "{}", out_of(&refused));
    assert!(!escaped.exists(), "the refused render wrote a file anyway");

    // No write root at all: writing is refused outright, reading still works.
    let no_write = bin().args(["render", &p("in/doc.figcraft"), "-o", &p("out/no.png"), "--automation-read-root", &p("in")]).output().unwrap();
    assert!(!no_write.status.success());
    assert!(out_of(&no_write).contains("no folder may be written"), "{}", out_of(&no_write));

    // A read outside every root is refused: `info` on the document with only `out` readable.
    let read_refused = bin().args(["info", &p("in/doc.figcraft"), "--automation-read-root", &p("out")]).output().unwrap();
    assert!(!read_refused.status.success());
    assert!(out_of(&read_refused).contains("may be read"), "{}", out_of(&read_refused));

    // `convert` and `run` take them as well, and a root that is not a folder is refused.
    let missing = bin().args(["convert", &p("in/doc.figcraft"), &p("out/c.svg"), "--automation-read-root", &p("missing")]).output().unwrap();
    assert!(!missing.status.success());
    assert!(out_of(&missing).contains("automation-read-root"), "{}", out_of(&missing));

    // Unconfined, the same render still writes wherever it is told.
    let plain = bin().args(["render", &p("in/doc.figcraft"), "-o", &escaped.to_string_lossy()]).output().unwrap();
    assert!(plain.status.success(), "{}", out_of(&plain));
    assert!(escaped.is_file());
    let _ = std::fs::remove_dir_all(&d);
}

/// An output path that is a symbolic link is written through, to its target, as `std::fs::write`
/// always did. Routing the CLI's writes through `file_access` for #833 would otherwise have
/// replaced the link with a regular file, because that write stages the bytes and renames them
/// into place.
#[cfg(unix)]
#[test]
fn an_unconfined_write_follows_a_symbolic_link() {
    let d = tmp("symlink-out");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("real")).unwrap();
    let p = |rel: &str| d.join(rel).to_string_lossy().into_owned();
    std::fs::write(d.join("in.json"), br#"[{"command":"shape.rectangle","params":{"x":0,"y":0,"width":40,"height":20}}]"#).unwrap();
    let made = bin().args(["run", &p("in.json"), "--out", &p("doc.figcraft")]).output().unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));

    let target = d.join("real/target.png");
    std::fs::write(&target, b"placeholder").unwrap();
    let link = d.join("link.png");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let out = bin().args(["render", &p("doc.figcraft"), "-o", &link.to_string_lossy()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink(), "the link is still a link");
    let written = std::fs::read(&target).unwrap();
    assert!(written.starts_with(b"\x89PNG"), "the target holds the render, not the placeholder");
    let _ = std::fs::remove_dir_all(&d);
}

/// `convert --library` (M6): a REST JSON screen whose instances of a kit's Button came in as frames
/// keeping the Button's key is written with instances of the kit's Button in their place.
#[test]
fn convert_links_rest_frames_to_a_library() {
    use figcraft_doc::{FIGMA_MAIN_KEY, NodeKind};
    use serde_json::json;
    let d = tmp("convert-library");
    let at = |x: f64, y: f64| json!([[1, 0, x], [0, 1, y]]);
    let rest = |name: &str, layers: serde_json::Value, components: serde_json::Value| {
        json!({"name": name, "document": {"id": "0:0", "type": "DOCUMENT", "children": [
            {"id": "0:1", "name": "Page", "type": "CANVAS", "children": layers}
        ]}, "components": components})
    };
    let kit = rest(
        "Kit",
        json!([{"id": "1:1", "name": "Button", "type": "COMPONENT", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40}}]),
        json!({"1:1": {"key": "key-button", "name": "Button"}}),
    );
    let screen = rest(
        "Screen",
        json!([
            {"id": "5:1", "name": "Go", "type": "INSTANCE", "componentId": "40:1", "relativeTransform": at(0.0, 0.0), "size": {"x": 80, "y": 40}},
            {"id": "9:1", "name": "Lost", "type": "INSTANCE", "componentId": "40:9", "relativeTransform": at(200.0, 0.0), "size": {"x": 10, "y": 10}}
        ]),
        json!({"40:1": {"key": "key-button", "remote": true}, "40:9": {"key": "key-elsewhere", "remote": true}}),
    );
    // A second library, holding the component the kit lacks.
    let more = rest(
        "More",
        json!([{"id": "3:1", "name": "Badge", "type": "COMPONENT", "relativeTransform": at(0.0, 0.0), "size": {"x": 10, "y": 10}}]),
        json!({"3:1": {"key": "key-elsewhere", "name": "Badge"}}),
    );
    let p = |name: &str| d.join(name).to_string_lossy().into_owned();
    std::fs::write(p("kit.json"), serde_json::to_vec(&kit).unwrap()).unwrap();
    std::fs::write(p("more.json"), serde_json::to_vec(&more).unwrap()).unwrap();
    std::fs::write(p("screen.json"), serde_json::to_vec(&screen).unwrap()).unwrap();
    for name in ["kit", "more"] {
        let mut lib = figcraft_engine::Session::new();
        lib.execute("file.open", &json!({"path": p(&format!("{name}.json"))})).unwrap();
        lib.execute("library.publish", &json!({})).unwrap();
        lib.execute("file.saveAs", &json!({"path": p(&format!("{name}.figcraft"))})).unwrap();
    }

    let out = bin().args(["convert", &p("screen.json"), &p("screen.figcraft"), "--library", &p("kit.figcraft")]).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("linked 1 frame(s), 1 unlinked"), "{err}");
    let doc = figcraft_engine::cmd::file::load(&p("screen.figcraft")).unwrap().0;
    let layer = |name: &str| doc.nodes().find(|n| n.name == name && !doc.is_remote(n.id)).unwrap();
    let NodeKind::Instance { component, .. } = layer("Go").kind else { panic!("Go is still {:?}", layer("Go").kind) };
    assert!(doc.is_remote(component) && doc.node(component).unwrap().name == "Button", "an instance of the kit's Button");
    let lost = layer("Lost");
    assert!(matches!(lost.kind, NodeKind::Frame) && lost.plugin_data.contains_key(FIGMA_MAIN_KEY), "no library has it");

    // --strict fails while a frame stays unlinked, and writes nothing.
    let out = bin().args(["convert", &p("screen.json"), &p("strict.svg"), "--library", &p("kit.figcraft"), "--strict"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("1 frame(s)"));
    assert!(!d.join("strict.svg").exists());

    // Two libraries that together have every component: both frames link, and --strict writes.
    let out = bin()
        .args(["convert", &p("screen.json"), &p("both.figcraft"), "--library", &p("kit.figcraft"), "--library", &p("more.figcraft"), "--strict"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("linked 2 frame(s), 0 unlinked"), "{err}");
    let doc = figcraft_engine::cmd::file::load(&p("both.figcraft")).unwrap().0;
    for (name, main) in [("Go", "Button"), ("Lost", "Badge")] {
        let n = doc.nodes().find(|n| n.name == name && !doc.is_remote(n.id)).unwrap();
        let NodeKind::Instance { component, .. } = n.kind else { panic!("{name} is still {:?}", n.kind) };
        assert!(doc.is_remote(component) && doc.node(component).unwrap().name == main, "{name}: an instance of {main}");
    }

    // OUT naming a library is refused, --in-place or not, and the library is left as it was.
    let kit_bytes = std::fs::read(p("kit.figcraft")).unwrap();
    // Also when the library is given with the spaces `library.add` trims.
    for (library, extra) in [(p("kit.figcraft"), &[][..]), (p("kit.figcraft"), &["--in-place"][..]), (format!(" {} ", p("kit.figcraft")), &[][..])] {
        let out = bin().args(["convert", &p("screen.json"), &p("kit.figcraft"), "--library", &library]).args(extra).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{extra:?}: {err}");
        assert!(err.contains("--library"), "{extra:?}: {err}");
        assert_eq!(std::fs::read(p("kit.figcraft")).unwrap(), kit_bytes, "{extra:?}: the library is unchanged");
    }

    // A library that can't be read, or a .figcraft that isn't a published library, is a usage
    // error before anything is written.
    for library in [p("missing.figcraft"), p("kit.json"), p("screen.figcraft")] {
        let out = bin().args(["convert", &p("screen.json"), &p("none.figcraft"), "--library", &library]).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{library}: {err}");
        assert!(err.contains("--library"), "{library}: {err}");
        assert!(!d.join("none.figcraft").exists());
    }
    let _ = std::fs::remove_dir_all(&d);
}
