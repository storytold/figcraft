//! `run --preview` and `export --sheet` (#3955).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-cli-preview-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs the CLI in `d`, with the installed fonts, since a build without craft-fonts has no others:
/// whether it succeeded, and its stderr.
fn cli(d: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_figcraft-cli")).current_dir(d).args(args).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

fn frame(i: usize, name: &str, title: &str) -> [Value; 2] {
    let id = format!("f{i}");
    [
        json!({"command": "node.create", "as": id, "params": {"type": "frame", "name": name, "x": i * 500, "y": 0, "width": 400, "height": 300}}),
        json!({"command": "text.create", "params": {"text": title, "parent": {"$ref": id}, "x": 20, "y": 20, "props": {"name": "Title", "fontSize": 32}}}),
    ]
}

fn script(d: &Path, steps: &[Value]) {
    std::fs::write(d.join("s.json"), json!(steps).to_string()).unwrap();
}

fn files(d: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

/// Several pages: a picture each and as many sheets as they need, and the text that runs out of
/// its frame named with its page and layer, on no other page.
#[test]
fn a_run_previews_every_page_and_names_the_overflowing_text() {
    let d = dir("many");
    let steps: Vec<Value> = (0..13)
        .flat_map(|i| {
            let title = if i == 2 { "A headline that is much too long for its frame" } else { "Short" };
            frame(i, &format!("Leaf/{}", i + 1), title)
        })
        .collect();
    script(&d, &steps);
    let (ok, err) = cli(&d, &["run", "s.json", "--out", "doc.figcraft", "--preview", "look"]);
    assert!(ok, "{err}");
    let look = files(&d.join("look"));
    assert_eq!(look.len(), 15, "{look:?}");
    for name in ["01-Leaf_1.png", "13-Leaf_13.png", "_sheet.png", "_sheet-2.png"] {
        assert!(look.iter().any(|f| f == name), "{name}: {look:?}");
        assert!(std::fs::read(d.join("look").join(name)).unwrap().starts_with(b"\x89PNG"));
    }
    assert!(err.contains("layout problems on 1 of 13 checked"), "{err}");
    assert!(err.contains("3 \"Leaf/3\", \"Title\": Text runs out of the frame"), "{err}");

    // The same sheets from `export`, over the exported files.
    let (ok, err) = cli(&d, &["export", "doc.figcraft", "-o", "out", "--sheet"]);
    assert!(ok && err.contains("3 \"Leaf/3\", \"Title\""), "{err}");
    assert_eq!(files(&d.join("out")).iter().filter(|f| f.starts_with("_sheet")).count(), 2);
    assert!(!cli(&d, &["export", "doc.figcraft", "-o", "one.png", "--sheet"]).0, "one picture has no sheet");
    let _ = std::fs::remove_dir_all(&d);
}

/// One page has one sheet and nothing to report; a script that fails writes no preview.
#[test]
fn one_page_has_one_sheet_and_a_failed_script_none() {
    let d = dir("one");
    let mut steps = frame(0, "Cover", "Short").to_vec();
    script(&d, &steps);
    let (ok, err) = cli(&d, &["run", "s.json", "--preview", "look"]);
    assert!(ok && err.contains("layout problems on 0 of 1 checked"), "{err}");
    assert_eq!(files(&d.join("look")), ["01-Cover.png", "_sheet.png"]);
    steps.push(json!({"command": "node.set", "params": {"id": 9999, "props": {"name": "x"}}}));
    script(&d, &steps);
    assert!(!cli(&d, &["run", "s.json", "--preview", "none"]).0);
    assert!(!d.join("none").exists());
    let _ = std::fs::remove_dir_all(&d);
}

/// Neither the saved result nor a file the script opened is replaced by a picture, and a frame named
/// like a sheet keeps its file beside the sheet.
#[test]
fn sheets_replace_no_file_of_the_run() {
    let d = dir("replace");
    script(&d, &frame(0, "_sheet", "Short"));
    let (ok, err) = cli(&d, &["run", "s.json", "--out", "look/_sheet.png", "--preview", "look"]);
    assert!(!ok && err.contains("would replace"), "{err}");
    assert_eq!(files(&d.join("look")), ["_sheet.png"], "only the saved result");
    let saved = std::fs::read(d.join("look/_sheet.png")).unwrap();
    script(&d, &[json!({"command": "file.open", "params": {"path": "look/_sheet.png"}})]);
    let (ok, err) = cli(&d, &["run", "s.json", "--preview", "look"]);
    assert!(!ok && err.contains("would replace"), "{err}");
    assert_eq!(std::fs::read(d.join("look/_sheet.png")).unwrap(), saved);
    // Nor a file a step wrote into a folder it was given, or the script itself.
    let mut steps = frame(0, "_sheet", "Short").to_vec();
    steps.push(json!({"command": "export.add", "params": {"ids": [{"$ref": "f0"}]}}));
    steps.push(json!({"command": "file.exportLayers", "params": {"ids": [{"$ref": "f0"}], "dir": "layers"}}));
    script(&d, &steps);
    let (ok, err) = cli(&d, &["run", "s.json", "--preview", "layers"]);
    assert!(!ok && err.contains("would replace"), "{err}");
    assert_eq!(files(&d.join("layers")), ["_sheet.png"]);
    std::fs::create_dir_all(d.join("own")).unwrap();
    std::fs::copy(d.join("s.json"), d.join("own/_sheet.png")).unwrap();
    assert!(!cli(&d, &["run", "own/_sheet.png", "--preview", "own"]).0);
    assert_eq!(files(&d.join("own")), ["_sheet.png"]);

    script(&d, &frame(0, "_sheet", "Short"));
    assert!(cli(&d, &["run", "s.json", "--out", "doc.figcraft"]).0);
    let (ok, err) = cli(&d, &["export", "doc.figcraft", "-o", "out", "--sheet"]);
    assert!(ok, "{err}");
    assert_eq!(files(&d.join("out")), ["_sheet 2.png", "_sheet.png"]);
    let _ = std::fs::remove_dir_all(&d);
}

/// What counts as a file of the run is what its steps opened: one read through a parameter of another
/// name is kept, and a layer's path in a result, or its name, is no file, so a preview into the same
/// folder works again.
#[test]
fn only_files_a_step_opened_are_kept() {
    let d = dir("opened");
    let tokens = json!({"color": {"red": {"$type": "color", "$value": "#ff0000"}}}).to_string();
    std::fs::create_dir_all(d.join("look")).unwrap();
    std::fs::write(d.join("look/01-Cover.png"), &tokens).unwrap();
    let import = json!({"command": "variable.import", "params": {"variables": "look/01-Cover.png"}});
    let cover = frame(0, "Cover", "A headline that is much too long for its frame");
    script(&d, &[&cover[..], &[import]].concat());
    let (ok, err) = cli(&d, &["run", "s.json", "--preview", "look"]);
    assert!(!ok && err.contains("would replace"), "{err}");
    assert_eq!(std::fs::read_to_string(d.join("look/01-Cover.png")).unwrap(), tokens);
    assert_eq!(files(&d.join("look")), ["01-Cover.png"]);

    script(&d, &[&cover[..], &[json!({"command": "design.audit", "params": {"scope": "document"}})]].concat());
    for _ in 0..2 {
        let args = ["run", "s.json", "--preview", "again", "--automation-write-root", "."];
        let out = Command::new(env!("CARGO_BIN_EXE_figcraft-cli")).current_dir(&d).args(args).output().unwrap();
        let (printed, err) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(printed.contains("/ Cover / Title\""), "the audit names the layer by its path: {printed}");
        assert!(out.status.success(), "{err}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `export --sheet` shows and numbers the frames as `run --preview` does: in reading order, those in
/// sections and on every page of the document. With `--page` it shows that page's, numbers unchanged.
#[test]
fn an_exported_sheet_is_the_previews() {
    let d = dir("same");
    let at = |mut steps: [Value; 2], x: i32, parent: Option<&str>| {
        steps[0]["params"]["x"] = json!(x);
        if let Some(parent) = parent {
            steps[0]["params"]["parent"] = json!({"$ref": parent});
        }
        steps
    };
    let long = "A headline that is much too long for its frame";
    let steps = [
        &at(frame(0, "Right", long), 1000, None)[..],
        &at(frame(1, "Left", "Short"), 0, None)[..],
        &[json!({"command": "node.create", "as": "sec", "params": {"type": "section", "x": 2000, "y": 0, "width": 600, "height": 500}})],
        &at(frame(2, "Inside", long), 50, Some("sec"))[..],
        &[json!({"command": "page.add", "params": {"name": "Second"}})],
        &at(frame(3, "Other", long), 0, None)[..],
    ]
    .concat();
    script(&d, &steps);
    let (ok, err) = cli(&d, &["run", "s.json", "--out", "doc.figcraft", "--preview", "look"]);
    assert!(ok, "{err}");
    let named = ["01-Left.png", "02-Right.png", "03-Inside.png", "04-Other.png", "_sheet.png"];
    assert_eq!(files(&d.join("look")), named);
    let problems = |err: &str| -> Vec<String> { err.lines().filter(|l| l.starts_with("  ")).map(str::to_string).collect() };
    let previewed = problems(&err);
    assert!(previewed.iter().any(|l| l.starts_with("  3 \"Inside\"")), "{err}");

    let (ok, err) = cli(&d, &["export", "doc.figcraft", "-o", "out", "--sheet"]);
    assert!(ok, "{err}");
    assert_eq!(problems(&err), previewed);
    let sheet = |dir: &str| std::fs::read(d.join(dir).join("_sheet.png")).unwrap();
    assert!(sheet("out") == sheet("look"), "the same picture");

    let (ok, err) = cli(&d, &["export", "doc.figcraft", "-o", "second", "--sheet", "--page", "Second"]);
    assert!(ok && err.contains("pages 4-4)"), "{err}");
    assert!(problems(&err).iter().all(|l| l.starts_with("  4 \"Other\"")), "{err}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A folder that can't be made fails the call and says so; the document is saved all the same.
#[test]
fn an_unwritable_preview_folder_fails_after_the_save() {
    let d = dir("unwritable");
    script(&d, &frame(0, "Cover", "Short"));
    std::fs::write(d.join("file"), "x").unwrap();
    let (ok, err) = cli(&d, &["run", "s.json", "--out", "doc.figcraft", "--preview", "file/look"]);
    assert!(!ok && err.contains("can't write the preview to file/look"), "{err}");
    assert!(d.join("doc.figcraft").exists());
    let _ = std::fs::remove_dir_all(&d);
}
