//! One raised run costs a large `.fig` file no extra peak memory (#3933). Reading the positions
//! maps the file a second time, and that mapping once came on top of a copy of the message and of
//! the main mapping: a 55 MB kit took gigabytes more. Each import runs in a process of its own, so
//! one peak doesn't hide the other. It takes seconds and gigabytes:
//! `cargo test -p figcraft-format --release --lib peak_memory -- --ignored --test-threads=1`.

use std::path::Path;
use std::process::Command;

use super::kiwi::Kv;
use super::{export, import};

/// The variable naming the file [`one_import`] imports.
const FILE: &str = "FIGCRAFT_PEAK_MEMORY_FIG";
const TEXTS: u64 = 100_000;
const CHARS: &str = "Body copy of a card, with a footnote1";

fn o(fields: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    Kv::Object(fields)
}

fn g(id: u64) -> Kv<'static> {
    o(vec![("sessionID", Kv::Uint(1)), ("localID", Kv::Uint(id))])
}

fn node(id: u64, parent: Option<u64>, ty: &'static str, mut more: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    let mut fields = vec![("guid", g(id)), ("phase", Kv::Enum("CREATED")), ("type", Kv::Enum(ty)), ("name", Kv::Str(format!("{ty} {id}")))];
    if let Some(parent) = parent {
        fields.push(("parentIndex", o(vec![("guid", g(parent)), ("position", Kv::Str(format!("{id:08}")))])));
    }
    fields.append(&mut more);
    o(fields)
}

/// A page of [`TEXTS`] texts, each with a style row on its last character; with `raised`, the
/// first text's row is a superscript.
fn file(raised: bool) -> Vec<u8> {
    let font = o(vec![("family", Kv::Str("Inter".into())), ("style", Kv::Str("Regular".into())), ("postscript", Kv::Str(String::new()))]);
    let ids: Vec<_> = CHARS.chars().enumerate().map(|(i, _)| Kv::Uint(u64::from(i + 1 == CHARS.len()))).collect();
    let text = |id: u64| {
        let mut row = vec![("styleID", Kv::Uint(1)), ("fontSize", Kv::Float(10.0))];
        row.extend((raised && id == 10).then_some(("fontVariantPosition", Kv::Enum("SUPER"))));
        let data = o(vec![
            ("characters", Kv::Str(CHARS.into())),
            ("characterStyleIDs", Kv::Array(ids.clone())),
            ("styleOverrideTable", Kv::Array(vec![o(row)])),
        ]);
        let size = o(vec![("x", Kv::Float(240.0)), ("y", Kv::Float(18.0))]);
        node(id, Some(2), "TEXT", vec![("size", size), ("fontName", font.clone()), ("fontSize", Kv::Float(14.0)), ("textData", data)])
    };
    let mut nodes = vec![node(1, None, "DOCUMENT", vec![]), node(2, Some(1), "CANVAS", vec![])];
    nodes.extend((10..10 + TEXTS).map(text));
    export::pack_canvas(export::SCHEMA, &o(vec![("nodeChanges", Kv::Array(nodes))])).unwrap()
}

/// This process's peak memory so far, in bytes.
#[cfg(target_os = "linux")]
fn peak_bytes() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let kb = status.lines().find_map(|l| l.strip_prefix("VmHWM:")).unwrap().trim().trim_end_matches("kB").trim();
    kb.parse::<u64>().unwrap() * 1024
}

/// This process's peak memory so far, in bytes.
#[cfg(windows)]
fn peak_bytes() -> u64 {
    let script = format!("(Get-Process -Id {}).PeakWorkingSet64", std::process::id());
    let out = Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
}

/// The peak memory of a process of its own that imports `path` through [`one_import`].
fn import_peak(path: &Path) -> u64 {
    let test = format!("{}::one_import", module_path!().split_once("::").unwrap().1);
    let out = Command::new(std::env::current_exe().unwrap())
        .args([test.as_str(), "--exact", "--ignored", "--nocapture", "--test-threads=1"])
        .env(FILE, path)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}{}", String::from_utf8_lossy(&out.stderr));
    // The line follows the harness's own `test … ... ` on the same line.
    let peak = stdout.lines().find_map(|l| l.split_once("peak bytes: ")).unwrap_or_else(|| panic!("no peak in {stdout}")).1;
    peak.trim().parse().unwrap()
}

/// Run by [`a_raised_run_costs_no_extra_peak_memory`] in a process of its own: imports the file
/// [`FILE`] names and prints the process's peak.
#[test]
#[ignore = "run by a_raised_run_costs_no_extra_peak_memory"]
fn one_import() {
    let Some(path) = std::env::var_os(FILE) else { return };
    let (doc, warnings) = import(&std::fs::read(path).unwrap(), "Peak").unwrap();
    assert_eq!(doc.node_count() as u64, TEXTS + 1, "{warnings:?}");
    println!("peak bytes: {}", peak_bytes());
}

#[test]
#[ignore = "heavy: --release --ignored, about 1 GB an import"]
fn a_raised_run_costs_no_extra_peak_memory() {
    let dir = std::env::temp_dir().join(format!("figcraft-peak-memory-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let peak = |raised: bool| {
        let path = dir.join(format!("raised-{raised}.fig"));
        std::fs::write(&path, file(raised)).unwrap();
        import_peak(&path)
    };
    let (plain, raised) = (peak(false), peak(true));
    std::fs::remove_dir_all(&dir).unwrap();
    println!("peak: {} MB plain, {} MB with a raised run", plain >> 20, raised >> 20);
    assert!(raised < plain + plain / 5, "a raised run took {} MB more", (raised - plain) >> 20);
}
