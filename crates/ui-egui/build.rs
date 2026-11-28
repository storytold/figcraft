//! Bake the contributor credits into the binary as static Rust tables. Nothing is read at run time.
//!
//! - contributors/contributors.json: commit stats per GitHub username, with a mark for whose people.toml
//!   entry is verified.
//! - contributors/people.toml: the names people chose for themselves. A name is used only when the
//!   JSON says the entry was verified (`people_entry`).
//!
//! A missing or malformed file gives empty tables (or no names) and a warning.
//!
//! Also bakes the UI string catalogs (`locales/<code>.toml`, see docs/translating.md) into sorted
//! static tables for `i18n`.

use std::fmt::Write as _;

use serde_json::Value;

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contributors");
    let json = read(&dir.join("contributors.json"), "the About window shows no contributors", |t| {
        serde_json::from_str::<Value>(t).map_err(|e| e.to_string())
    })
    .unwrap_or(Value::Null);
    let people = read(&dir.join("people.toml"), "contributors are shown by username only", |t| t.parse::<toml::Table>().map_err(|e| e.to_string()))
        .unwrap_or_default();
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("credits.rs");
    if let Err(e) = std::fs::write(&out, generate(&json, &people)) {
        println!("cargo::warning=writing {}: {e}", out.display());
    }
    let locales_out = out.with_file_name("locales.rs");
    if let Err(e) = std::fs::write(&locales_out, locales()) {
        println!("cargo::warning=writing {}: {e}", locales_out.display());
    }
    let fonts_out = out.with_file_name("egui_fonts.rs");
    if let Err(e) = std::fs::write(&fonts_out, egui_fonts()) {
        println!("cargo::warning=writing {}: {e}", fonts_out.display());
    }
}

/// `pub static EGUI_FONTS`: egui's default faces (`epaint_default_fonts`), each Brotli-compressed into
/// OUT_DIR for `theme::packed_default_definitions`, which the browser version draws with instead of
/// egui's own copy (#2720). A face that can't be packed is left out and the UI falls back to the
/// others, with a warning.
fn egui_fonts() -> String {
    use epaint_default_fonts as f;
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let faces: [(&str, &[u8]); 5] = [
        ("Hack", f::HACK_REGULAR),
        ("Ubuntu-Light", f::UBUNTU_LIGHT),
        ("egui-icons", f::EGUI_ICONS),
        ("NotoEmoji-Regular", f::NOTO_EMOJI_REGULAR),
        ("emoji-icon-font", f::EMOJI_ICON),
    ];
    // Only the browser build and the tests use them; a desktop build packs them quickly and links none.
    let quality = if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") { 11 } else { 1 };
    let mut o = String::from("pub static EGUI_FONTS: &[(&str, &[u8], usize)] = &[\n");
    for (name, bytes) in faces {
        let path = out_dir.join(format!("egui-font-{name}.br"));
        let params = brotli::enc::BrotliEncoderParams { quality, lgwin: 24, ..Default::default() };
        let mut packed = Vec::new();
        let written = brotli::BrotliCompress(&mut &bytes[..], &mut packed, &params).and_then(|_| std::fs::write(&path, &packed));
        match written {
            Ok(()) => {
                let _ = writeln!(o, "    ({name:?}, include_bytes!({:?}), {}),", path.display().to_string(), bytes.len());
            }
            Err(e) => println!("cargo::warning=packing egui font {name}: {e}; the UI draws without it"),
        }
    }
    o.push_str("];\n");
    o
}

/// `pub static LANGS: &[Lang]`: every `locales/*.toml`, English first. Each language's tables
/// (sorted by key) are serialized and Brotli-compressed into OUT_DIR, and `i18n` unpacks a language
/// only when the UI first looks a string up in it: the ~65,000 rows of 27 languages would
/// otherwise be several megabytes of the browser build, nearly all of it never read.
fn locales() -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
    println!("cargo::rerun-if-changed={}", dir.display());
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let mut files: Vec<_> =
        std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    // By code, so "es" comes before "es-419".
    files.sort_by_key(|p| (p.file_stem().is_none_or(|s| s != "en"), p.file_stem().map(ToOwned::to_owned)));
    let langs: Vec<_> = files
        .into_iter()
        .filter_map(|path| {
            let t = read(&path, "the language is left out", |t| t.parse::<toml::Table>().map_err(|e| e.to_string()))?;
            Some((path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), path, t))
        })
        .collect();
    let mut o = format!("static LANG_TABLE: [Lang; {}] = [\n", langs.len());
    for (code, path, t) in &langs {
        let meta = |k: &str| t.get("meta").and_then(|m| m.get(k)).and_then(toml::Value::as_str).unwrap_or("").to_string();
        // A regional catalog ("es-419") overlays its language's ("es"), if there is one.
        let parent = code.split_once('-').and_then(|(base, _)| langs.iter().position(|(c, ..)| c == base)).unwrap_or(0);
        let mut raw = Vec::new();
        for name in ["ui", "commands", "menu"] {
            table(&mut raw, path, t.get(name));
        }
        let packed_path = out_dir.join(format!("locale-{code}.br"));
        let packed = {
            // Brotli's best setting packs the catalogs about a sixth smaller than zlib's (#2720).
            let params = brotli::enc::BrotliEncoderParams { quality: 11, lgwin: 24, ..Default::default() };
            let mut out = Vec::new();
            brotli::BrotliCompress(&mut raw.as_slice(), &mut out, &params).map(|_| out)
        };
        let written = packed.map_err(|e| e.to_string()).and_then(|p| std::fs::write(&packed_path, p).map_err(|e| e.to_string()));
        if let Err(e) = written {
            println!("cargo::warning=packing {}: {e}; the language shows English", path.display());
            let _ = std::fs::write(&packed_path, []);
        }
        let _ = writeln!(
            o,
            "    Lang {{ code: {code:?}, name: {:?}, draft: {}, parent: {parent}, packed: include_bytes!({:?}), unpacked_len: {}, tables: std::sync::OnceLock::new() }},",
            meta("name"),
            !meta("status").is_empty(),
            packed_path.display().to_string(),
            raw.len(),
        );
    }
    o.push_str("];\npub static LANGS: &[Lang] = &LANG_TABLE;\n");
    o
}

/// Append one catalog table: its row count, then per row the key and either a string (tag 0) or
/// plural forms (tag 1: one, few, many, other; `other` required). Strings are a little-endian u32
/// byte length and their UTF-8, `u32::MAX` for an absent form. Rows are sorted by key (byte
/// order), as the lookup's binary search needs. `i18n::unpack` reads this back.
fn table(o: &mut Vec<u8>, path: &std::path::Path, t: Option<&toml::Value>) {
    let mut rows: Vec<_> = t.and_then(toml::Value::as_table).map(|t| t.iter().collect()).unwrap_or_default();
    rows.sort_by(|a, b| a.0.cmp(b.0));
    let mut body = Vec::new();
    let mut count = 0u32;
    for (k, v) in rows {
        let s = |k: &str| v.get(k).and_then(toml::Value::as_str);
        match (v.as_str(), s("other")) {
            (Some(text), _) => {
                put(&mut body, Some(k));
                body.push(0);
                put(&mut body, Some(text));
            }
            (None, Some(other)) => {
                put(&mut body, Some(k));
                body.push(1);
                for form in [s("one"), s("few"), s("many")] {
                    put(&mut body, form.map(str::trim).filter(|f| !f.is_empty()));
                }
                put(&mut body, Some(other));
            }
            _ => {
                println!("cargo::warning={}: `{k}` is neither a string nor plural forms with `other`; left out", path.display());
                continue;
            }
        }
        count += 1;
    }
    o.extend_from_slice(&count.to_le_bytes());
    o.extend_from_slice(&body);
}

fn put(o: &mut Vec<u8>, s: Option<&str>) {
    match s {
        Some(s) => {
            o.extend_from_slice(&u32::try_from(s.len()).unwrap_or(u32::MAX - 1).to_le_bytes());
            o.extend_from_slice(s.as_bytes());
        }
        None => o.extend_from_slice(&u32::MAX.to_le_bytes()),
    }
}

fn read<T>(path: &std::path::Path, fallback: &str, parse: impl Fn(&str) -> Result<T, String>) -> Option<T> {
    println!("cargo::rerun-if-changed={}", path.display());
    let r = std::fs::read_to_string(path).map_err(|e| e.to_string()).and_then(|t| parse(&t));
    if let Err(e) = &r {
        println!("cargo::warning={}: {e}; {fallback}", path.display());
    }
    r.ok()
}

/// A non-empty string field of someone's people.toml entry, as a Rust `Option<&str>` literal.
fn name(v: Option<&str>) -> String {
    match v.map(str::trim).filter(|s| !s.is_empty()) {
        Some(x) => format!("Some({x:?})"),
        None => "None".into(),
    }
}

fn s(v: &Value, k: &str) -> String {
    format!("{:?}", v.get(k).and_then(Value::as_str).unwrap_or(""))
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn rows(json: &Value, k: &str) -> Vec<Value> {
    json.get(k).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn generate(json: &Value, people: &toml::Table) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "pub static TOTAL_COMMITS: u64 = {};", n(json, "commits"));
    let _ = writeln!(o, "pub static CONTRIBUTORS: &[Contributor] = &[");
    for c in rows(json, "contributors") {
        let login = c.get("login").and_then(Value::as_str).unwrap_or("");
        if login.is_empty() {
            continue;
        }
        // Names only from a verified, self-chosen people.toml entry.
        let entry = people.get("people").and_then(|p| p.get(login)).filter(|_| c.get("people_entry").and_then(Value::as_bool) == Some(true));
        let field = |k: &str| entry.and_then(|e| e.get(k)).and_then(toml::Value::as_str);
        let synced = entry.and_then(|e| e.get("sync_github_name")).and_then(toml::Value::as_bool) == Some(true);
        let display = field("display_name")
            .filter(|s| !s.trim().is_empty())
            .or_else(|| if synced { c.get("github_name").and_then(Value::as_str) } else { None });
        let _ = writeln!(
            o,
            "    Contributor {{ login: {login:?}, display_name: {}, real_name: {}, prs: {}, commits: {}, lines_added: {}, lines_deleted: {}, binary_added: {}, binary_deleted: {}, first_commit: {}, last_commit: {} }},",
            name(display),
            name(field("real_name")),
            n(&c, "prs"),
            n(&c, "commits"),
            n(&c, "lines_added"),
            n(&c, "lines_deleted"),
            n(&c, "binary_added"),
            n(&c, "binary_deleted"),
            s(&c, "first_commit"),
            s(&c, "last_commit"),
        );
    }
    let _ = writeln!(o, "];");
    let _ = writeln!(o, "pub static MODELS: &[Model] = &[");
    for m in rows(json, "models") {
        let _ = writeln!(
            o,
            "    Model {{ company: {}, model: {}, version: {}, commits: {}, lines_added: {}, lines_deleted: {} }},",
            s(&m, "company"),
            s(&m, "model"),
            s(&m, "version"),
            n(&m, "commits"),
            n(&m, "lines_added"),
            n(&m, "lines_deleted"),
        );
    }
    let _ = writeln!(o, "];");
    o
}
