//! The catalog checks: every key the code looks up is in the English catalog, no catalog has keys
//! the code doesn't use, and placeholders match English. A missing translation reads English and
//! fails nothing: [`missing_translations_report`] lists them (`cargo xtask i18n-report`).

use std::collections::BTreeSet;

use super::{
    Decimal, Forms, LANGS, Lang, Plural, Text, chain, counted, counted_by, decimal_in, decimal_plural, fill, find, local_numbers_in, lookup, plural,
    plural_one, resolve, writes_right_to_left,
};

/// Keys looked up from data rather than written as `tr("…")` in the code: the main menu's
/// submenu names (the engine's menu catalog) and labels of engine and document enums.
fn dynamic_keys() -> BTreeSet<String> {
    let mut keys: BTreeSet<String> = figcraft_engine::catalog::MENU.iter().flat_map(|m| m.menu.split('/')).map(str::to_string).collect();
    keys.extend(dynamic_labels().into_iter().map(str::to_string));
    keys.extend(super::ENGINE_FRAMES.map(str::to_string));
    keys
}

/// Labels from engine and document data the UI shows through `tr(x.label())` and isn't written as
/// a literal anywhere in the UI: node kinds (and the Design panel header's plurals), blend modes,
/// stroke caps and width profiles, effects, brushes, image filters, frame preset categories, Dev Mode
/// properties, comment filters and sorts, change kinds, the live status.
// shortcut: a hand-kept list; enumerate each enum's `ALL` here when a label goes missing in review.
const DATA_LABELS: &[&str] = &[
    "Added",
    "Align",
    "All comments",
    "Alpha",
    "Angle",
    "Background blur",
    "Black & white",
    "Blend",
    "Bristle",
    "Circle",
    "Color burn",
    "Color dodge",
    "Component",
    "Component set",
    "Component sets",
    "Confetti",
    "Content",
    "Cool",
    "Darken",
    "Desktop",
    "Difference",
    "Direction",
    "Distance",
    "Dots",
    "Drop shadow",
    "Duo",
    "Ellipses",
    "Exclude",
    "Excludes",
    "Exclusion",
    "Eye",
    "Fade",
    "Fills",
    "Frames",
    "Glass",
    "Group",
    "Groups",
    "Hard light",
    "Hue",
    "Ink",
    "Inner shadow",
    "Instances",
    "Intersect",
    "Intersects",
    "Joining…",
    "Layer blur",
    "Leaves",
    "Lighten",
    "Line arrow",
    "Lines",
    "Luminance",
    "Luminosity",
    "Mono",
    "Multi",
    "Multiply",
    "Muted",
    "No status",
    "Noise",
    "Normal",
    "Only your threads",
    "Padding",
    "Paper",
    "Pass through",
    "Phone",
    "Pinch",
    "Plasma",
    "Plus darker",
    "Plus lighter",
    "Polygons",
    "Presentation",
    "Progressive",
    "Rectangles",
    "Removed",
    "Reversed triangle",
    "Ribbon",
    "Rings",
    "Rounded",
    "Screen",
    "Sections",
    "Shader",
    "Slices",
    "Social media",
    "Soft light",
    "Sort by date",
    "Sort by page",
    "Square",
    "Stars",
    "Strokes",
    "Style",
    "Subtract",
    "Subtracts",
    "Swirl",
    "Tablet",
    "Taper",
    "Taper both ends",
    "Text align",
    "Texts",
    "Texture",
    "Triangle arrow",
    "Uniform",
    "Union",
    "Unions",
    "Unread",
    "Vectors",
    "Vivid",
    "Warm",
    "Watch",
    "Waves",
    "Wedge",
    "Weight",
];

/// Labels of engine enums the UI shows through `tr(x.label())`, read from the engine, plus [`DATA_LABELS`].
fn dynamic_labels() -> Vec<&'static str> {
    use figcraft_engine::keymap::{GESTURES, Group};
    let mut v: Vec<&'static str> = figcraft_engine::ToolId::ALL.iter().map(|t| t.label()).collect();
    v.extend(figcraft_engine::vectoredit::VTool::ALL.iter().map(|t| t.label()));
    // Board shapes, stamps and code languages (the board tools' flyouts and the contextual bar).
    v.extend(figcraft_doc::BoardShape::every().map(|b| b.label()));
    v.extend(figcraft_doc::ShapeSet::ALL.iter().map(|s| s.label()));
    v.extend(figcraft_doc::Stamp::ALL.iter().map(|b| b.label()));
    v.extend(figcraft_doc::Sticker::ALL.iter().map(|k| k.label()));
    v.extend(figcraft_doc::TapePattern::ALL.iter().chain([&figcraft_doc::TapePattern::Image]).map(|t| t.label()));
    v.extend(figcraft_doc::CodeLanguage::ALL.iter().map(|l| l.label()));
    v.extend(figcraft_engine::board::MindSides::ALL.iter().map(|m| m.label()));
    v.extend(figcraft_engine::board_templates::TEMPLATES.iter().map(|t| t.name));
    v.extend(Group::ALL.iter().map(|g| g.label()));
    v.extend(GESTURES.iter().flat_map(|(_, label, mac, other)| [*label, *mac, *other]));
    v.extend(DATA_LABELS);
    v.push(figcraft_engine::live::TOO_LARGE_TO_JOIN);
    // The starter templates' names, descriptions and kinds.
    v.extend(figcraft_engine::templates::TEMPLATES.iter().flat_map(|t| [t.name, t.description, t.kind.label()]));
    v
}

/// Ids of main-menu items whose label isn't the command's (besides a closing "…").
fn menu_worded_differently() -> BTreeSet<&'static str> {
    let bare = |s: &'static str| s.trim_end_matches('…');
    figcraft_engine::catalog::MENU
        .iter()
        .filter(|m| figcraft_engine::find_command(m.id).is_some_and(|c| bare(c.label) != bare(m.label)))
        .map(|m| m.id)
        .collect()
}

/// The string literals passed to `tr`, `trf`, `trn` and `tr_noop` in this crate's sources.
fn used_keys() -> BTreeSet<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut keys = BTreeSet::new();
    for path in sources(&dir) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with("_tests.rs") || name == "i18n.rs" {
            continue;
        }
        keys.extend(literals(&std::fs::read_to_string(&path).unwrap(), LOOKUPS));
    }
    keys
}

/// Every `.rs` file under `dir`, in subdirectories too, leaving out test code: `tests.rs` and
/// anything under a `tests` directory.
fn sources(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                out.extend(sources(&path));
            }
        } else if name.ends_with(".rs") && name != "tests.rs" {
            out.push(path);
        }
    }
    out
}

/// The importers' fixed notes: the string literals passed to `warn` in the `.fig` and REST import
/// sources. The import report shows a note translated when the catalog has it, so each one is a key
/// `en.toml` (and every complete language) must have, and an entry for a note the importers no
/// longer give shows up as unused.
fn importer_notes() -> BTreeSet<String> {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../format/src");
    let mut keys = BTreeSet::new();
    for dir in ["fig", "rest"] {
        // The module root sits beside its directory (`fig.rs` + `fig/`) or inside it (`fig/mod.rs`).
        let root = src.join(format!("{dir}.rs"));
        for path in sources(&src.join(dir)).into_iter().chain(root.exists().then_some(root)) {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            // export.rs and export/ warn about what a `.fig` export leaves out, not about an import.
            if name.contains("tests") || name == "export.rs" || path.starts_with(src.join("fig/export")) {
                continue;
            }
            keys.extend(literals(&std::fs::read_to_string(&path).unwrap(), &["warn("]));
        }
    }
    // The `.fig` mapping itself is craft-fig's (`craft_fig::rest`); its notes are ours to translate.
    let rest = craft_fig_src().join("rest");
    for path in sources(&rest).into_iter().chain([rest.with_extension("rs")]) {
        if !path.file_name().unwrap().to_string_lossy().contains("tests") {
            keys.extend(literals(&std::fs::read_to_string(&path).unwrap(), &["warn("]));
        }
    }
    keys
}

/// Why shader code can't be drawn: the templates `figcraft_doc::ShaderError` carries, each given to
/// `fail(` in the shader language's source. The Design panel shows them translated.
fn shader_errors() -> BTreeSet<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../doc/src/shader_code.rs");
    literals(&std::fs::read_to_string(path).unwrap(), &["fail("]).into_iter().collect()
}

/// The `src` directory of the craft-fig sources this build uses, as Cargo resolved them.
fn craft_fig_src() -> std::path::PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // Unfiltered, `cargo metadata` needs every target's packages (accesskit_ios, ...) in Cargo's
    // cache, and `--offline` cannot fetch them; a build fetches only the host's. Filter to the host.
    let version = std::process::Command::new(&cargo).arg("-vV").output().unwrap();
    let version = String::from_utf8(version.stdout).unwrap();
    let host = version.lines().find_map(|l| l.strip_prefix("host: ")).expect("cargo -vV names its host");
    let out = std::process::Command::new(&cargo)
        .args(["metadata", "--format-version", "1", "--offline", "--filter-platform", host])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(out.status.success(), "cargo metadata: {}", String::from_utf8_lossy(&out.stderr));
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let package = meta["packages"].as_array().unwrap().iter().find(|p| p["name"] == "craft-fig").expect("craft-fig is a dependency");
    std::path::Path::new(package["manifest_path"].as_str().unwrap()).parent().unwrap().join("src")
}

/// The lookup functions whose first argument is a catalog key.
const LOOKUPS: &[&str] = &["tr(", "trf(", "trn(", "trn_decimal(", "tr_noop("];

/// The first-argument string literals of the functions `fns` (each with its `(`) in `src`.
fn literals(src: &str, fns: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    for f in fns {
        let mut from = 0;
        while let Some(i) = src.get(from..).and_then(|s| s.find(f)) {
            let at = from + i;
            from = at + f.len();
            let prev = src.get(..at).and_then(|s| s.chars().next_back());
            if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let rest = src.get(from..).unwrap().trim_start();
            if let Some(lit) = rest.strip_prefix('"').and_then(string_literal) {
                out.push(lit);
            }
        }
    }
    out
}

/// A Rust string literal's value (after its opening quote), up to the closing quote.
fn string_literal(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '\n' => {
                    while chars.peek().is_some_and(|c| c.is_whitespace()) {
                        chars.next();
                    }
                }
                c => out.push(c),
            },
            c => out.push(c),
        }
    }
    None
}

fn placeholders(s: &str) -> BTreeSet<&str> {
    s.split('{').skip(1).filter_map(|p| p.split_once('}').map(|(name, _)| name)).collect()
}

fn forms(t: &Text) -> Vec<&'static str> {
    match t {
        Text::Plain(s) => vec![s],
        Text::Plural(Forms { one, few, many, other }) => one.iter().chain(few).chain(many).copied().chain([*other]).collect(),
    }
}

/// The browser build bakes in every catalog: a row is a key and a two-word entry, not an entry
/// with room for four strings.
#[test]
fn a_catalog_row_is_four_words() {
    assert_eq!(std::mem::size_of::<Text>(), 2 * std::mem::size_of::<usize>());
    assert_eq!(std::mem::size_of::<(&str, Text)>(), 4 * std::mem::size_of::<usize>());
}

fn english() -> &'static Lang {
    LANGS.first().filter(|l| l.code == "en").expect("locales/en.toml is baked in first")
}

#[test]
fn every_key_in_the_code_is_in_the_english_catalog_and_no_other() {
    let used: BTreeSet<String> = used_keys().into_iter().chain(dynamic_keys()).chain(importer_notes()).chain(shader_errors()).collect();
    let en: BTreeSet<String> = english().ui().iter().map(|(k, _)| k.to_string()).collect();
    let missing: Vec<_> = used.difference(&en).collect();
    let unused: Vec<_> = en.difference(&used).collect();
    assert!(
        missing.is_empty(),
        "keys missing from locales/en.toml:\n{}",
        missing.iter().map(|k| format!("{k:?} = {k:?}")).collect::<Vec<_>>().join("\n")
    );
    assert!(unused.is_empty(), "keys in locales/en.toml the code doesn't use: {unused:?}");
}

#[test]
fn english_text_is_its_key_except_plurals() {
    for (k, t) in english().ui() {
        if let Text::Plain(s) = t {
            // "Fill|sizing": the same English as "Fill", translated apart (a context after `|`).
            assert_eq!(k.split('|').next(), Some(*s), "an English entry differs from its key (the key is the English text)");
        }
    }
    assert!(english().commands().is_empty() && english().menu().is_empty(), "English command labels come from the engine");
    assert!(english().engine().is_empty(), "English refusals come from the engine (figcraft_engine::MESSAGES)");
}

/// The keys `[engine]` entries translate: the engine's refusals, with their English text.
fn engine_messages() -> &'static [(&'static str, &'static str)] {
    figcraft_engine::MESSAGES
}

/// The ids `[commands]` entries translate: every command and every main-menu item.
fn command_ids() -> BTreeSet<&'static str> {
    figcraft_engine::all_commands()
        .iter()
        .map(|c| c.id)
        .chain(figcraft_engine::catalog::MENU.iter().map(|m| m.id).filter(|id| !id.is_empty()))
        .collect()
}

#[test]
fn catalogs_have_known_keys_and_matching_placeholders() {
    let en = english();
    let ids = command_ids();
    for lang in LANGS {
        assert!(!lang.name.is_empty(), "{}: [meta] name is missing", lang.code);
        for (k, t) in lang.ui() {
            let src = find(en.ui(), k).unwrap_or_else(|| panic!("{}: unknown key {k:?}", lang.code));
            let want = placeholders(forms(src).last().unwrap());
            for (i, form) in forms(t).iter().enumerate() {
                let got = placeholders(form);
                // A "one" form may spell the count out ("una capa").
                let ok = if matches!(t, Text::Plural(Forms { one: Some(_), .. })) && i == 0 { got.is_subset(&want) } else { got == want };
                assert!(ok, "{}: {k:?} has placeholders {got:?}, English has {want:?}", lang.code);
            }
            assert_eq!(matches!(t, Text::Plural(_)), matches!(src, Text::Plural(_)), "{}: {k:?} plural or not as in English", lang.code);
        }
        for (id, t) in lang.commands().iter().chain(lang.menu()) {
            assert!(ids.contains(id), "{}: unknown command id {id:?}", lang.code);
            assert!(matches!(t, Text::Plain(s) if !s.trim().is_empty()), "{}: {id:?} is empty or plural", lang.code);
        }
        for (id, _) in lang.menu() {
            assert!(menu_worded_differently().contains(id), "{}: [menu] {id:?} reads like the command; [commands] covers it", lang.code);
        }
        for (key, t) in lang.engine() {
            let english = engine_messages().iter().find(|(k, _)| k == key).map(|(_, e)| *e);
            let english = english.unwrap_or_else(|| panic!("{}: unknown [engine] key {key:?}", lang.code));
            assert!(matches!(t, Text::Plain(s) if !s.trim().is_empty()), "{}: [engine] {key:?} is empty or plural", lang.code);
            let got = placeholders(forms(t)[0]);
            assert_eq!(got, placeholders(english), "{}: [engine] {key:?} placeholders differ from English", lang.code);
        }
    }
}

/// What each language lacks: UI strings, command labels and menu wordings that read as in English
/// because neither its catalog nor the one it overlays has them. It prints them and always passes.
#[test]
fn missing_translations_report() {
    let ids = command_ids();
    let worded = menu_worded_differently();
    for (i, lang) in LANGS.iter().enumerate().filter(|(_, l)| l.code != "en") {
        let own = || chain(i).filter(|l| l.code != "en");
        let ui: Vec<_> = english().ui().iter().map(|(k, _)| *k).filter(|k| own().all(|l| find(l.ui(), k).is_none())).collect();
        let commands: Vec<_> = ids.iter().filter(|id| own().all(|l| find(l.commands(), id).is_none())).collect();
        let menu: Vec<_> = worded.iter().filter(|id| own().all(|l| find(l.menu(), id).is_none())).collect();
        let engine: Vec<_> = engine_messages().iter().map(|(k, _)| *k).filter(|k| own().all(|l| find(l.engine(), k).is_none())).collect();
        println!(
            "{}: {} UI strings, {} command labels, {} menu wordings, {} engine messages missing",
            lang.code,
            ui.len(),
            commands.len(),
            menu.len(),
            engine.len()
        );
        for k in ui {
            println!("  {k:?}");
        }
        for id in commands {
            println!("  [commands] {id}");
        }
        for id in menu {
            println!("  [menu] {id}");
        }
        for key in engine {
            println!("  [engine] {key}");
        }
    }
}

#[test]
fn lookups_fall_back_to_english_and_fill_placeholders() {
    assert_eq!(fill("Delete {name}?", &[("name", &"Frame {1}")]), "Delete Frame {1}?");
    assert_eq!(fill("{a} and {b", &[("a", &1)]), "1 and {b");
    assert!(lookup(0, "no such key").is_none());
    assert_eq!(resolve("system", Some("es_ES.UTF-8")), resolve("es", None));
    assert_eq!(resolve("system", None), 0);
    assert_eq!(resolve("xx-YY", None), 0);
    let es = resolve("es-419", None);
    assert_ne!(es, 0, "Spanish is baked in");
    // A key Spanish lacks reads English; Spanish entries read Spanish.
    let (k, t) = LANGS[es].ui().first().unwrap();
    assert!(matches!(lookup(es, k), Some(x) if std::ptr::eq(x, t)));
}

/// A refusal from the engine reads in the UI language by its stable key, its command id and batch
/// step kept; English reads exactly as the engine's text (what the control channel returns).
#[test]
fn engine_refusals_read_in_the_ui_language_with_english_fallback() {
    use figcraft_engine::EngineError;
    use figcraft_engine::board::NEEDS_BOARD;
    let es = LANGS.iter().position(|l| l.code == "es").unwrap();
    assert!(LANGS[es].draft);
    let refused = EngineError::Disabled("board.sticky".into(), NEEDS_BOARD.into());
    assert_eq!(super::engine_error_in(0, &refused), refused.to_string(), "English reads as the engine");
    let shown = super::engine_error_in(es, &refused);
    let reason = find(LANGS[es].engine(), "board.needsBoard").map(forms).unwrap()[0];
    assert!(shown.contains(reason) && shown.contains("`board.sticky`") && !shown.contains(NEEDS_BOARD), "{shown}");
    assert_ne!(shown, refused.to_string());
    // In a batch, the step is kept.
    let step = EngineError::Disabled("board.sticky".into(), format!("step 3: {NEEDS_BOARD}"));
    let shown = super::engine_error_in(es, &step);
    assert!(shown.contains(reason) && shown.contains('3') && !shown.contains("step 3"), "{shown}");
    // Every refusal reads in every language, the English text where its catalog has no entry.
    for (i, lang) in LANGS.iter().enumerate() {
        for (key, english) in engine_messages() {
            let e = EngineError::Disabled("x.y".into(), (*english).into());
            let want = chain(i).find_map(|l| find(l.engine(), key)).map_or(*english, |t| forms(t)[0]);
            assert!(super::engine_error_in(i, &e).contains(want), "{}: {key}", lang.code);
        }
    }
    // A language whose catalog lacks the key: English.
    let untranslated = |i: usize| LANGS[i].code != "en" && chain(i).all(|c| find(c.engine(), "board.needsBoard").is_none());
    if let Some(i) = (0..LANGS.len()).find(|&i| untranslated(i)) {
        assert!(super::engine_error_in(i, &refused).contains(NEEDS_BOARD), "{}", LANGS[i].code);
    }
    // An error the window itself raised keeps its English and reads in the UI language.
    let ru = LANGS.iter().position(|l| l.code == "ru").unwrap();
    let style = EngineError::Other("Could not read the copied style.".into());
    assert_eq!(super::engine_error_in(ru, &style), super::try_tr_in(ru, "Could not read the copied style.").unwrap());
    let svg = EngineError::Other(fill(crate::menus::SVG_OVER_LIMIT, &[("bytes", &1024)]));
    assert_eq!(svg.to_string(), "SVG exceeds the 1024-byte import limit");
    let shown = super::engine_error_in(ru, &svg);
    assert!(shown.contains("1024") && shown != svg.to_string() && !shown.contains("{bytes}"), "{shown}");
    // Errors that aren't known refusals read as the engine wrote them.
    for e in [EngineError::Disabled("x.y".into(), "not a known reason".into()), EngineError::NoDocument] {
        assert_eq!(super::engine_error_in(es, &e), e.to_string());
    }
}

#[test]
fn a_live_failure_the_ui_knows_is_read_back_for_translation() {
    use figcraft_engine::live::TOO_LARGE_TO_JOIN;
    let reason = TOO_LARGE_TO_JOIN.replace("{mb}", "1024");
    assert!(matches!(crate::live::failure_text(&reason), std::borrow::Cow::Owned(t) if t == reason));
    assert!(matches!(crate::live::failure_text("Couldn't reach the server"), std::borrow::Cow::Borrowed(_)));
    // Someone's spotlight you don't follow is said with the banner's translated text.
    let spotlight = format!("Hana{}", figcraft_engine::live::SPOTLIGHTING_SUFFIX);
    assert!(matches!(crate::live::failure_text(&spotlight), std::borrow::Cow::Owned(t) if t == "Hana is spotlighting"));
}

#[test]
fn system_languages_pick_the_first_one_with_a_catalog() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    assert_eq!(code("system", Some("fr-CA")), "fr");
    assert_eq!(code("system", Some("de_CH.UTF-8")), "de");
    assert_eq!(code("system", Some("cs_CZ.UTF-8")), "cs");
    assert_eq!(code("system", Some("cs-CZ,en-US")), "cs");
    assert_eq!(code("cs", None), "cs");
    assert_eq!(code("system", Some("pt-BR")), "pt-BR");
    assert_eq!(code("system", Some("tr_TR.UTF-8")), "tr");
    assert_eq!(code("system", Some("id_ID.UTF-8")), "id");
    assert_eq!(code("system", Some("vi_VN.UTF-8")), "vi");
    // Portugal's Portuguese and a bare "pt" read the Brazilian catalog.
    assert_eq!(code("system", Some("pt-PT")), "pt-BR");
    assert_eq!(code("pt", None), "pt-BR");
    // An OS list: the first language there is a catalog for (English counts). Marathi has no
    // catalog (Dutch and Hindi gained one; `mr` keeps exercising the no-catalog path).
    assert_eq!(code("system", Some("mr-IN,de-DE,en-US")), "de");
    assert_eq!(code("system", Some("mr-IN, en-US,fr-FR")), "en");
    assert_eq!(code("system", Some("mr,da")), "en");
    assert_eq!(code("system", Some("mr,sv")), "sv");
    assert_eq!(code("fr", Some("de-DE")), "fr", "a chosen language beats the system's");
}

#[test]
fn italian_is_picked_for_italian_locales() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["it", "it-IT", "it-CH", "it_IT.UTF-8"] {
        assert_eq!(code("system", Some(tag)), "it", "{tag}");
    }
    let it = LANGS.iter().position(|l| l.code == "it").unwrap();
    assert_eq!(LANGS[it].name, "Italiano");
    assert!(LANGS[it].draft);
    assert!(!plural_one(it, 0) && plural_one(it, 1) && !plural_one(it, 2));
}

#[test]
fn hindi_is_picked_for_hindi_locales() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["hi", "hi-IN", "hi_IN.UTF-8", "hi-Deva-IN"] {
        assert_eq!(code("system", Some(tag)), "hi", "{tag}");
    }
    assert_eq!(code("hi", None), "hi", "pref.language hi");
    let hi = LANGS.iter().position(|l| l.code == "hi").unwrap();
    assert_eq!(LANGS[hi].name, "हिन्दी");
    assert!(LANGS[hi].draft);
    // CLDR: 0 and 1 take "one" in Hindi.
    assert!(plural_one(hi, 0) && plural_one(hi, 1) && !plural_one(hi, 2) && !plural_one(hi, 11));
}

#[test]
fn swedish_is_picked_for_swedish_locales() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["sv", "sv-SE", "sv-FI", "sv_SE.UTF-8"] {
        assert_eq!(code("system", Some(tag)), "sv", "{tag}");
    }
    let sv = LANGS.iter().position(|l| l.code == "sv").unwrap();
    assert!(!plural_one(sv, 0) && plural_one(sv, 1) && !plural_one(sv, 2));
}

#[test]
fn bosnian_tags_and_integer_plurals() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["bs", "bs-BA", "bs-Latn-BA", "bs_BA.UTF-8"] {
        assert_eq!(code("system", Some(tag)), "bs", "{tag}");
    }
    let bs = LANGS.iter().position(|l| l.code == "bs").unwrap();
    assert_eq!(LANGS[bs].name, "Bosanski");
    assert!(LANGS[bs].draft);
    for n in [1, 21, 31, 101, 1001] {
        assert_eq!(plural("bs", n), Plural::One, "{n}");
    }
    for n in [2, 3, 4, 22, 24, 102] {
        assert_eq!(plural("bs", n), Plural::Few, "{n}");
    }
    for n in [0, 5, 11, 12, 14, 20, 111, 112] {
        assert_eq!(plural("bs", n), Plural::Other, "{n}");
    }
    // "one" covers 21 and 31 too, so every form keeps the count.
    for (key, text) in LANGS[bs].ui() {
        if let Text::Plural(Forms { one, few, other, .. }) = text {
            for form in [*one, *few, Some(*other)].into_iter().flatten() {
                assert!(form.contains("{n}"), "{key}: {form}");
            }
        }
    }
    let layers = [1, 3, 5, 21].map(|n| fill(counted(bs, "{n} layers", n), &[("n", &n)]));
    assert_eq!(layers, ["1 sloj", "3 sloja", "5 slojeva", "21 sloj"]);
}

#[test]
fn latin_american_spanish_overlays_spanish() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["es-419", "es-MX", "es-AR", "es_CO.UTF-8", "es-US", "es-Latn-MX"] {
        assert_eq!(code("system", Some(tag)), "es-419", "{tag}");
    }
    for tag in ["es", "es-ES", "es_ES.UTF-8", "es-GQ"] {
        assert_eq!(code("system", Some(tag)), "es", "{tag}");
    }
    let es = LANGS.iter().position(|l| l.code == "es").unwrap();
    let la = LANGS.iter().position(|l| l.code == "es-419").unwrap();
    assert_eq!(LANGS[la].parent, es);
    assert!(es < la, "the picker lists Español first");
    // Its own wording, else Spanish's, else English's.
    for (k, _) in LANGS[es].ui().iter().filter(|(k, _)| find(LANGS[la].ui(), k).is_none()) {
        assert!(lookup(la, k).is_some_and(|t| std::ptr::eq(t, find(LANGS[es].ui(), k).unwrap())), "{k:?}");
    }
    let undo = |i: usize| chain(i).find_map(|l| find(l.commands(), "edit.undo")).map(forms);
    assert_eq!(undo(la), undo(es), "command labels fall back too");
    // An overlay lists only what differs from the catalog under it.
    for lang in LANGS.iter().filter(|l| l.parent != 0) {
        let under = &LANGS[lang.parent];
        for (table, base) in
            [(lang.ui(), under.ui()), (lang.commands(), under.commands()), (lang.menu(), under.menu()), (lang.engine(), under.engine())]
        {
            for (k, t) in table {
                let same = find(base, k).is_some_and(|b| forms(b) == forms(t));
                assert!(!same, "{}: {k:?} reads as in {}", lang.code, under.code);
            }
        }
    }
}

#[test]
fn french_and_portuguese_count_zero_as_singular() {
    let one = |code: &str, n: usize| plural_one(LANGS.iter().position(|l| l.code == code).unwrap(), n);
    for code in ["fr", "pt-BR"] {
        assert!(one(code, 0) && one(code, 1) && !one(code, 2), "{code}");
    }
    for code in ["en", "es", "de", "cs", "pl"] {
        for n in [0, 1, 2, 3, 4, 5, 21] {
            assert_eq!(one(code, n), n == 1, "{code}: {n}");
        }
    }
}

#[test]
fn japanese_korean_chinese_and_vietnamese_have_no_plural_forms() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    assert_eq!(code("system", Some("ja-JP")), "ja");
    assert_eq!(code("system", Some("ko_KR.UTF-8")), "ko");
    assert_eq!(code("system", Some("vi-VN")), "vi");
    assert_eq!(code("system", Some("ja,en-US")), "ja");
    assert_eq!(LANGS[resolve("vi", None)].name, "Tiếng Việt");
    assert!(LANGS[resolve("vi", None)].draft);
    for code in ["ja", "ko", "th", "zh-Hans", "zh-Hant", "vi"] {
        let lang = LANGS.iter().position(|l| l.code == code).unwrap();
        assert!(!plural_one(lang, 0) && !plural_one(lang, 1) && !plural_one(lang, 2), "{code}");
        let ones: Vec<_> = LANGS[lang].ui().iter().filter(|(_, t)| matches!(t, Text::Plural(Forms { one: Some(_), .. }))).map(|(k, _)| k).collect();
        assert!(ones.is_empty(), "{code}: plural entries give only `other`: {ones:?}");
    }
}

#[test]
fn georgian_is_picked_for_georgian_locales() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["ka", "ka-GE", "ka_GE.UTF-8"] {
        assert_eq!(code("system", Some(tag)), "ka", "{tag}");
    }
}

#[test]
fn arabic_tags_and_count_neutral_forms() {
    let ar = LANGS.iter().position(|l| l.code == "ar").unwrap();
    assert_eq!(LANGS[ar].name, "العربية");
    for tag in ["ar", "ar-SA", "ar_EG.UTF-8", "ar_AE@arabic"] {
        assert_eq!(resolve("system", Some(tag)), ar, "{tag}");
        assert_eq!(resolve(tag, None), ar, "{tag}");
    }
    let counts = [0, 1, 2, 3, 10, 11, 99, 100, 102, 103, 111, 200, 1000];
    for (key, text) in LANGS[ar].ui() {
        if let Text::Plural(Forms { one, few, many, other }) = text {
            assert!(one.is_none() && few.is_none() && many.is_none(), "{key}: count-neutral wording uses only other");
            for n in counts {
                assert_eq!(counted(ar, key, n), *other, "{key}, {n}");
                assert!(fill(other, &[("n", &n)]).contains(&n.to_string()));
            }
        }
    }
}

#[test]
fn right_to_left_languages_mirror_the_window() {
    for code in ["ar", "ar-SA", "AR", "he", "he-IL", "fa", "ur", "ckb", "yi"] {
        assert!(writes_right_to_left(code), "{code}");
    }
    for code in ["en", "", "es-419", "zh-Hans", "tr", "ru", "arn", "hey"] {
        assert!(!writes_right_to_left(code), "{code}");
    }
    // Every catalog that mirrors is one of them, and the Arabic and Hebrew ones do.
    assert!(LANGS.iter().any(|l| l.code == "ar" && writes_right_to_left(l.code)));
    assert!(LANGS.iter().any(|l| l.code == "he" && writes_right_to_left(l.code)));
    assert!(!writes_right_to_left(LANGS[0].code), "English reads left to right");
}

#[test]
fn hebrew_tags_and_plurals() {
    let he = LANGS.iter().position(|l| l.code == "he").expect("locales/he.toml is baked in");
    assert_eq!(LANGS[he].name, "עברית");
    for tag in ["he", "he-IL", "he_IL.UTF-8", "iw", "iw-IL", "iw_IL.UTF-8"] {
        assert_eq!(resolve(tag, None), he, "{tag}");
        assert_eq!(resolve("system", Some(tag)), he, "{tag}");
    }
    assert!(!plural_one(he, 0) && plural_one(he, 1) && !plural_one(he, 2) && !plural_one(he, 5));
    let singular = fill(counted(he, "{n} layers", 1), &[("n", &1)]);
    let dual = fill(counted(he, "{n} layers", 2), &[("n", &2)]);
    assert_eq!(singular, "1 שכבה");
    assert_eq!(dual, "2 שכבות");
}

#[test]
fn the_built_in_hebrew_face_draws_the_hebrew_catalog() {
    if !figcraft_text::CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Hebrew" && f.style == "Regular") {
        eprintln!("built without craft-fonts' Noto Sans Hebrew; skipping");
        return;
    }
    let Some(face) = figcraft_text::face_with_char('א', &["Noto Sans Hebrew"]) else {
        panic!("the supplied Noto Sans Hebrew face must draw Hebrew");
    };
    let he = &LANGS[LANGS.iter().position(|l| l.code == "he").unwrap()];
    let letters: BTreeSet<char> = he
        .ui()
        .iter()
        .chain(he.commands())
        .chain(he.menu())
        .flat_map(|(_, t)| forms(t))
        .flat_map(str::chars)
        .filter(|c| matches!(u32::from(*c), 0x05D0..=0x05EA))
        .collect();
    assert!(letters.len() >= 27);
    let missing: String = letters.iter().filter(|c| !face.has_char(**c)).collect();
    assert!(missing.is_empty(), "Hebrew catalog glyphs missing from the embedded face: {missing:?}");
}

#[test]
fn the_built_in_arabic_face_draws_the_arabic_catalog() {
    if !figcraft_text::CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Arabic" && f.style == "Regular") {
        eprintln!("built without craft-fonts' Noto Sans Arabic; skipping");
        return;
    }
    let Some(face) = figcraft_text::face_with_char('ع', &["Noto Sans Arabic"]) else {
        panic!("the supplied Noto Sans Arabic face must draw Arabic");
    };
    let ar = &LANGS[LANGS.iter().position(|l| l.code == "ar").unwrap()];
    let letters: BTreeSet<char> = ar
        .ui()
        .iter()
        .chain(ar.commands())
        .chain(ar.menu())
        .flat_map(|(_, t)| forms(t))
        .flat_map(str::chars)
        .filter(|c| matches!(u32::from(*c), 0x0600..=0x06FF))
        .collect();
    assert!(letters.len() > 28);
    let missing: String = letters.iter().filter(|c| !face.has_char(**c)).collect();
    assert!(missing.is_empty(), "Arabic catalog glyphs missing from the embedded face: {missing:?}");
}

/// Release builds embed craft-fonts' Noto Sans Georgian (`theme::install_fonts`' built-in faces),
/// since Inter and egui's fonts have no Georgian: it draws every Georgian letter the catalog uses.
#[test]
fn the_built_in_georgian_face_draws_the_georgian_catalog() {
    let Some(face) = figcraft_text::find_face("Noto Sans Georgian", "Regular").filter(|f| f.family == "Noto Sans Georgian") else {
        eprintln!("built without craft-fonts' Noto Sans Georgian; skipping");
        return;
    };
    let ka = &LANGS[LANGS.iter().position(|l| l.code == "ka").unwrap()];
    let georgian = |c: &char| matches!(u32::from(*c), 0x10A0..=0x10FF | 0x1C90..=0x1CBF | 0x2D00..=0x2D2F);
    let mut letters: BTreeSet<char> = BTreeSet::new();
    for (_, t) in ka.ui().iter().chain(ka.commands()).chain(ka.menu()) {
        letters.extend(forms(t).into_iter().flat_map(str::chars).filter(georgian));
    }
    assert!(letters.len() > 30, "{letters:?}");
    let missing: String = letters.iter().filter(|c| !face.has_char(**c)).collect();
    assert!(missing.is_empty(), "no glyph for {missing:?}");
}

#[test]
fn chinese_tags_pick_simplified_or_traditional() {
    let code = |pref: &str, system: Option<&str>| LANGS[resolve(pref, system)].code;
    for tag in ["zh-CN", "zh_CN.UTF-8", "zh-SG", "zh-Hans", "zh-Hans-CN", "zh-Hans-HK", "zh"] {
        assert_eq!(code("system", Some(tag)), "zh-Hans", "{tag}");
    }
    // Taiwan, Hong Kong, Macau and Hant read Traditional Chinese, never Simplified.
    for tag in ["zh-TW", "zh-HK", "zh-MO", "zh-Hant", "zh-Hant-TW", "zh_TW.UTF-8", "zh-Hant-HK"] {
        assert_eq!(code("system", Some(tag)), "zh-Hant", "{tag}");
        assert_eq!(code(tag, None), "zh-Hant", "{tag}");
    }
    // An explicit Hans still reads Simplified, whatever the region.
    assert_eq!(code("system", Some("zh-Hans-TW")), "zh-Hans");
    assert_eq!(code("system", Some("zh-TW,ja-JP")), "zh-Hant");
    assert_eq!(code("system", Some("ja-JP,zh-TW")), "ja");
}

#[test]
fn traditional_chinese_is_a_draft_in_the_taiwan_design_terms() {
    let zh = LANGS.iter().position(|l| l.code == "zh-Hant").expect("locales/zh-Hant.toml is baked in");
    assert_eq!(LANGS[zh].name, "繁體中文（台灣）");
    assert!(LANGS[zh].draft, "a machine-drafted catalog stays a draft until a native speaker reviews it");
    // Spot checks for the Taiwan design terms the catalog is written in.
    assert!(matches!(lookup(zh, "Canvas"), Some(Text::Plain("畫布"))));
    assert!(matches!(lookup(zh, "Layers"), Some(Text::Plain("圖層"))));
    assert!(matches!(lookup(zh, "Frame"), Some(Text::Plain("框架"))));
    assert!(matches!(lookup(zh, "Component"), Some(Text::Plain("元件"))));
    assert!(matches!(lookup(zh, "Constraints"), Some(Text::Plain("約束"))));
    assert!(matches!(lookup(zh, "Fill"), Some(Text::Plain("填色"))));
    assert!(matches!(lookup(zh, "Stroke"), Some(Text::Plain("邊框"))));
    assert!(matches!(lookup(zh, "Export"), Some(Text::Plain("匯出"))));
    assert!(matches!(lookup(zh, "Version"), Some(Text::Plain("版本"))));
    assert!(matches!(lookup(zh, "Prototype"), Some(Text::Plain("原型"))));
}

/// Changing the preference and reading it back keeps the Chinese tag; the tag still resolves to
/// the same catalog after the preferences are saved and loaded (a restart).
#[test]
fn traditional_chinese_switches_and_the_preference_persists() {
    let mut s = figcraft_engine::Session::new();
    s.execute("pref.language", &serde_json::json!({"language": "zh-TW"})).unwrap();
    assert_eq!(s.prefs.language, "zh-TW");
    assert_eq!(LANGS[resolve(&s.prefs.language, None)].code, "zh-Hant");
    let saved = serde_json::to_string(&s.prefs).unwrap();
    let loaded: figcraft_engine::Prefs = serde_json::from_str(&saved).unwrap();
    assert_eq!(loaded.language, "zh-TW");
    assert_eq!(LANGS[resolve(&loaded.language, None)].code, "zh-Hant");
    s.execute("pref.language", &serde_json::json!({"language": "zh-Hans"})).unwrap();
    assert_eq!(LANGS[resolve(&s.prefs.language, None)].code, "zh-Hans");
    s.execute("pref.language", &serde_json::json!({"language": "zh-Hant"})).unwrap();
    assert_eq!(LANGS[resolve(&s.prefs.language, None)].code, "zh-Hant");
}

#[test]
fn the_key_scanner_reads_rust_literals() {
    let src = r#"x(tr("A \"b\"")); trf(
        "C {n}", &[]); attr("no"); tr_noop("D\
          E"); tr(label);"#;
    assert_eq!(literals(src, LOOKUPS), vec!["A \"b\"", "C {n}", "DE"]);
    assert_eq!(literals(r#"self.warn("a note"); s.warn(format!("{n}")); forewarn("no")"#, &["warn("]), vec!["a note"]);
}

#[test]
fn czech_integer_plurals() {
    assert_eq!(plural("cs", 1), Plural::One);
    for n in [2, 3, 4] {
        assert_eq!(plural("cs", n), Plural::Few, "{n}");
    }
    for n in [0, 5, 11, 12, 21, 22, 100, 1_000_000] {
        assert_eq!(plural("cs", n), Plural::Other, "{n}");
    }
}

#[test]
fn russian_language_tags_and_integer_plurals() {
    let ru = LANGS.iter().position(|l| l.code == "ru").unwrap();
    for tag in ["ru", "ru-RU", "ru_RU.UTF-8", "RU", "ru-BY", "ru-Cyrl-RU"] {
        assert_eq!(resolve(tag, None), ru, "{tag}");
        assert_eq!(resolve("system", Some(tag)), ru, "{tag}");
    }
    assert_eq!(resolve("system", Some("mr,ru-RU,en-US")), ru);
    for n in [1, 21, 31, 101, 1_001] {
        assert_eq!(plural("ru", n), Plural::One, "{n}");
    }
    for n in [2, 3, 4, 22, 23, 24, 102, 104, 1_002] {
        assert_eq!(plural("ru", n), Plural::Few, "{n}");
    }
    for n in [0, 5, 10, 11, 12, 13, 14, 19, 20, 25, 100, 111, 112, 114, 1_000_000] {
        assert_eq!(plural("ru", n), Plural::Many, "{n}");
    }
}

#[test]
fn polish_integer_plurals() {
    assert_eq!(plural("pl", 1), Plural::One);
    for n in [2, 3, 4, 22, 23, 24, 102, 104, 1_002] {
        assert_eq!(plural("pl", n), Plural::Few, "{n}");
    }
    for n in [0, 5, 10, 11, 12, 13, 14, 19, 20, 21, 25, 31, 100, 101, 111, 112, 114, 1_000_000] {
        assert_eq!(plural("pl", n), Plural::Many, "{n}");
    }
}

#[test]
fn french_spanish_and_portuguese_take_many_for_whole_millions() {
    let at = |code: &str| LANGS.iter().position(|l| l.code == code).unwrap();
    for code in ["fr", "es", "es-419", "pt-BR"] {
        // Whole millions past the 32-bit range too (a `usize` count on the web).
        for n in [1_000_000, 2_000_000, 7_000_000, 1_000_000_000, 5_000_000_000, 1_000_000_000_000] {
            assert_eq!(plural(code, n), Plural::Many, "{code}: {n}");
            assert_eq!(decimal_plural(code, n, 0, 0), Plural::Many, "{code}: {n}");
            assert_eq!(Decimal::new(n as f64, 1).plural(code), Plural::Many, "{code}: {n}");
        }
        for n in [2, 5, 999_999, 1_000_001, 1_500_000, 2_000_001, 5_000_000_001] {
            assert_eq!(plural(code, n), Plural::Other, "{code}: {n}");
            assert_eq!(Decimal::new(n as f64, 1).plural(code), Plural::Other, "{code}: {n}");
        }
        // 1,000,000.5 has a fraction: not `many`.
        assert_ne!(decimal_plural(code, 1_000_000, 1, 5), Plural::Many, "{code}");
    }
    for code in ["fr", "pt-BR"] {
        assert_eq!(plural(code, 0), Plural::One, "{code}");
        assert_eq!(plural(code, 1), Plural::One, "{code}");
    }
    assert_eq!(plural("es", 0), Plural::Other);
    assert_eq!(plural("es", 1), Plural::One);
    // Their catalogs translate every English plural with a `many` form, and 1,000,000 picks it.
    let english_plurals: Vec<_> = LANGS[0].ui().iter().filter(|(_, t)| matches!(t, Text::Plural(_))).map(|(k, _)| *k).collect();
    assert!(!english_plurals.is_empty());
    for code in ["fr", "es", "pt-BR"] {
        for key in &english_plurals {
            let many = match find(LANGS[at(code)].ui(), key) {
                Some(Text::Plural(Forms { many: Some(many), .. })) => *many,
                _ => panic!("{code}: {key:?} has no plural entry with a `many` form"),
            };
            assert_eq!(counted(at(code), key, 1_000_000), many, "{code}: {key}");
        }
    }
    let layers = |code: &str| [0, 1, 2, 1_000_000, 1_000_001].map(|n| counted(at(code), "{n} layers", n));
    assert_eq!(layers("fr"), ["{n} calque", "{n} calque", "{n} calques", "{n} de calques", "{n} calques"]);
    assert_eq!(layers("es"), ["{n} capas", "{n} capa", "{n} capas", "{n} de capas", "{n} capas"]);
    assert_eq!(layers("es-419"), layers("es"));
    assert_eq!(layers("pt-BR"), ["{n} camada", "{n} camada", "{n} camadas", "{n} de camadas", "{n} camadas"]);
    // An entry without `many` reads `other`, as Czech's do.
    let cs = at("cs");
    let other = |key: &str| match find(LANGS[cs].ui(), key) {
        Some(Text::Plural(Forms { many: None, other, .. })) => *other,
        _ => panic!("{key}: a Czech plural without `many`"),
    };
    assert_eq!(counted_by(cs, "{n} layers", |_| Plural::Many), other("{n} layers"));
}

#[test]
fn plural_fallback_uses_the_language_of_its_catalog() {
    // A plural es-419 doesn't overlay reads Spanish's entry under Spanish's rule.
    let es = LANGS.iter().position(|l| l.code == "es").unwrap();
    let la = LANGS.iter().position(|l| l.code == "es-419").unwrap();
    for n in [1, 21] {
        assert_eq!(counted(la, "{n} layers", n), counted(es, "{n} layers", n), "{n}");
    }
    // Unsupported optional categories use other; existing one/other languages are unchanged.
    for code in ["en", "es", "de"] {
        for n in [0, 2, 11, 21, 1_000_001] {
            assert_eq!(plural(code, n), Plural::Other, "{code}: {n}");
        }
        assert_eq!(plural(code, 1), Plural::One, "{code}");
    }
    for code in ["en", "de"] {
        assert_eq!(plural(code, 1_000_000), Plural::Other, "{code}");
    }
    assert_eq!(counted(0, "{n} layers", 21), "{n} layers");
    assert_eq!(counted(0, "unknown {n}", 21), "unknown {n}");
}

#[test]
fn decimal_counts_are_written_with_their_cldr_operands() {
    let d = |n: f64, decimals: usize| {
        let d = Decimal::new(n, decimals);
        (d.text, d.operands)
    };
    assert_eq!(d(1.5, 1), ("1.5".into(), Some((1, 1, 5))));
    assert_eq!(d(1.25, 2), ("1.25".into(), Some((1, 2, 25))));
    assert_eq!(d(1.04, 2), ("1.04".into(), Some((1, 2, 4))));
    // Trailing zeros are dropped: a whole count is written as an integer.
    assert_eq!(d(30.0, 1), ("30".into(), Some((30, 0, 0))));
    assert_eq!(d(1.50, 2), ("1.5".into(), Some((1, 1, 5))));
    assert_eq!(d(0.04, 1), ("0".into(), Some((0, 0, 0))));
    assert_eq!(d(-0.04, 1), ("0".into(), Some((0, 0, 0))));
    assert_eq!(d(-2.5, 1), ("-2.5".into(), Some((2, 1, 5))));
    assert_eq!(d(2.0, 0), ("2".into(), Some((2, 0, 0))));
    assert_eq!(d(1e30, 1).1, Some((u64::MAX, 0, 0)));
    assert_eq!(d(f64::NAN, 1).1, None);
    assert_eq!(Decimal::new(f64::INFINITY, 1).plural("ru"), Plural::Other);
    // The UI language's separator, as `trn_decimal` writes `{n}`.
    assert_eq!(local_numbers_in(&Decimal::new(1.5, 1).text, "ru"), "1,5");
    assert_eq!(local_numbers_in(&Decimal::new(1.5, 1).text, "en"), "1.5");
}

/// CLDR's category for each catalog language at 0.5, 1.1, 1.5, 2.3 and 1.12.
fn decimal_rule(code: &str) -> Option<[Plural; 5]> {
    use Plural::{Few, Many, One, Other};
    Some(match code {
        "cs" => [Many, Many, Many, Many, Many],
        "bs" => [Other, One, Other, Few, Other],
        "fr" | "pt-BR" => [One, One, One, Other, One],
        "hi" | "bn" | "he" => [One, Other, Other, Other, Other],
        "fa" => [One, Other, Other, Other, Other],
        "en" | "de" | "es" | "es-419" | "it" | "nl" | "sv" | "fi" | "tr" | "ka" | "ta" | "ar" | "id" | "ru" | "pl" | "ja" | "ko" | "th" | "vi"
        | "zh-Hans" | "zh-Hant" => [Other, Other, Other, Other, Other],
        _ => return None,
    })
}

#[test]
fn persian_tags_and_plurals() {
    let fa = LANGS.iter().position(|l| l.code == "fa").expect("locales/fa.toml is baked in");
    assert_eq!(LANGS[fa].name, "فارسی");
    for tag in ["fa", "fa-IR", "fa_IR.UTF-8"] {
        assert_eq!(resolve("system", Some(tag)), fa, "{tag}");
        assert_eq!(resolve(tag, None), fa, "{tag}");
    }
    // Persian counts 0 and 1 as singular (CLDR `one` = i = 0 or n = 1); 0.5 is `one` too.
    assert!(plural_one(fa, 0) && plural_one(fa, 1) && !plural_one(fa, 2) && !plural_one(fa, 5));
    assert_eq!(Decimal::new(0.5, 1).plural("fa"), Plural::One);
    assert_eq!(Decimal::new(1.1, 1).plural("fa"), Plural::Other);
    assert!(writes_right_to_left(LANGS[fa].code), "Persian mirrors the window");
}

#[test]
fn every_catalog_language_has_its_decimal_plural_rule() {
    let counts = [(0.5, 1), (1.1, 1), (1.5, 1), (2.3, 1), (1.12, 2)];
    for lang in LANGS {
        let want = decimal_rule(lang.code).unwrap_or_else(|| panic!("{}: add its CLDR decimal rule to `decimal_plural` and this test", lang.code));
        for ((n, decimals), want) in counts.into_iter().zip(want) {
            assert_eq!(Decimal::new(n, decimals).plural(lang.code), want, "{}: {n}", lang.code);
        }
    }
    // Bosnian reads the fraction digits like an integer: 0.21 one, 0.22 few, 0.11 and 0.12 other.
    for (f, want) in [(21, Plural::One), (22, Plural::Few), (11, Plural::Other), (12, Plural::Other), (14, Plural::Other)] {
        assert_eq!(decimal_plural("bs", 0, 2, f), want, "0.{f}");
    }
}

#[test]
fn decimal_counts_without_a_fraction_keep_the_integer_rule() {
    for lang in LANGS {
        for n in (0..=200).chain([1_000, 1_000_000]) {
            assert_eq!(decimal_plural(lang.code, n, 0, 0), plural(lang.code, n), "{}: {n}", lang.code);
            assert_eq!(Decimal::new(n as f64, 1).plural(lang.code), plural(lang.code, n), "{}: {n}", lang.code);
        }
    }
}

#[test]
fn decimal_counts_pick_the_catalog_form() {
    let key = "the page hosting FigCraft didn't confirm it within {n} seconds";
    let at = |code: &str| LANGS.iter().position(|l| l.code == code).unwrap();
    let pick = |code: &str, n: f64| counted_by(at(code), key, |c| Decimal::new(n, 1).plural(c));
    assert!(pick("en", 1.5).ends_with("{n} seconds"));
    assert!(pick("en", 1.0).ends_with("{n} second"));
    assert!(pick("fr", 1.5).ends_with("{n} seconde"));
    assert!(pick("fr", 2.5).ends_with("{n} secondes"));
    // Czech decimals read `many` (genitive singular), whole counts their integer forms.
    assert!(pick("cs", 1.5).ends_with("{n} sekundy"));
    assert!(pick("cs", 5.0).ends_with("{n} sekund"));
    assert!(pick("cs", 1.0).ends_with("{n} sekundy"));
}

#[test]
fn decimal_counts_are_filled_in_the_languages_separator() {
    let key = "the page hosting FigCraft didn't confirm it within {n} seconds";
    let at = |code: &str| LANGS.iter().position(|l| l.code == code).unwrap();
    assert_eq!(decimal_in(at("en"), key, 1.5, 1, &[]), "the page hosting FigCraft didn't confirm it within 1.5 seconds");
    assert_eq!(decimal_in(at("en"), key, 30.0, 1, &[]), "the page hosting FigCraft didn't confirm it within 30 seconds");
    assert!(decimal_in(at("fr"), key, 1.5, 1, &[]).ends_with(" 1,5 seconde"));
    assert!(decimal_in(at("cs"), key, 2.25, 2, &[]).ends_with(" 2,25 sekundy"));
    assert_eq!(decimal_in(at("en"), "{n} of {total}", 0.5, 1, &[("total", &2)]), "0.5 of 2");
    // The current language, whichever another test left: the count is filled in, never `{n}`.
    let shown = crate::save_unconfirmed(1_500);
    assert!(shown.contains("1.5") || shown.contains("1,5"), "{shown}");
}

#[test]
fn the_language_preference_takes_language_codes() {
    let mut s = figcraft_engine::Session::new();
    assert_eq!(s.prefs.language, "system");
    s.execute("pref.language", &serde_json::json!({"language": "es-419"})).unwrap();
    assert_eq!(s.prefs.language, "es-419");
    for bad in ["", "../es", "es--ES", "abcdefghi"] {
        assert!(s.execute("pref.language", &serde_json::json!({"language": bad})).is_err(), "{bad:?}");
    }
}

/// A damaged packed catalog reads as no catalog (the UI shows English), never as partial or
/// misparsed rows.
#[test]
fn damaged_packed_catalogs_are_refused() {
    let lang = &LANGS[LANGS.iter().position(|l| l.code == "sv").unwrap()];
    assert!(super::unpack(lang.packed, lang.unpacked_len).is_some_and(|t| t.ui.len() == lang.ui().len()));
    assert!(super::unpack(&lang.packed[..lang.packed.len() / 2], lang.unpacked_len).is_none(), "truncated stream");
    assert!(super::unpack(lang.packed, lang.unpacked_len + 1).is_none(), "declared size too large");
    assert!(super::unpack(lang.packed, lang.unpacked_len - 1).is_none(), "declared size too small");
}
