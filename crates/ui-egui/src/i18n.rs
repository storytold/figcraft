//! The UI language: lookups over the string catalogs in `crates/ui-egui/locales/` (one TOML file
//! per language, baked in by build.rs; see docs/translating.md).
//!
//! Keys are the English text as written in the code: `tr("Fill")`,
//! `trf("Delete {name}", &[("name", &name)])`, `trn("{n} layers", count)`. A key a catalog lacks
//! shows its English text, so the UI never shows a raw key. Command labels are looked up by command
//! id ([`command`]), and the engine's refusals by their stable key ([`engine_error`]): ids, the CLI,
//! MCP and the control channel stay English.

use std::borrow::Cow;
use std::fmt::Display;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One catalog entry. Two words: the plural forms sit behind a reference, so the ~65,000 unpacked
/// rows don't each carry four strings' worth of space (about 450 KB of the browser build).
pub enum Text {
    Plain(&'static str),
    Plural(&'static Forms),
}

/// Optional language-specific plural forms, with `other` as the fallback.
pub struct Forms {
    pub one: Option<&'static str>,
    pub few: Option<&'static str>,
    pub many: Option<&'static str>,
    pub other: &'static str,
}

/// A language's catalog (generated from `locales/<code>.toml`). Its tables are baked in
/// compressed and unpacked the first time they are read ([`Lang::ui`]), so only the languages the
/// UI shows take memory, and the browser build carries a fraction of their size.
pub struct Lang {
    pub code: &'static str,
    /// The language's own name for itself (the language picker shows it untranslated).
    pub name: &'static str,
    /// A draft (`[meta] status` set): waiting for a native speaker's review, or reviewed and waiting for
    /// a maintainer's approval.
    pub draft: bool,
    /// Index into [`LANGS`] of the catalog a regional one overlays ("es" under "es-419": it lists
    /// only what differs), else 0 (English).
    pub parent: usize,
    /// The Brotli-compressed tables (build.rs `table` writes the layout [`unpack`] reads).
    packed: &'static [u8],
    unpacked_len: usize,
    tables: OnceLock<Tables>,
}

/// One language's unpacked tables.
#[derive(Default)]
struct Tables {
    ui: Vec<(&'static str, Text)>,
    commands: Vec<(&'static str, Text)>,
    menu: Vec<(&'static str, Text)>,
    engine: Vec<(&'static str, Text)>,
}

impl Lang {
    /// UI strings by English text, sorted.
    pub fn ui(&'static self) -> &'static [(&'static str, Text)] {
        &self.tables().ui
    }

    /// Command labels by command id, sorted.
    pub fn commands(&'static self) -> &'static [(&'static str, Text)] {
        &self.tables().commands
    }

    /// Main-menu labels by command id where the menu words it differently ("Fill" in Select
    /// matching for "Select same fill"), sorted.
    pub fn menu(&'static self) -> &'static [(&'static str, Text)] {
        &self.tables().menu
    }

    /// The engine's refusals by stable key ([`figcraft_engine::MESSAGES`]), sorted.
    pub fn engine(&'static self) -> &'static [(&'static str, Text)] {
        &self.tables().engine
    }

    fn tables(&'static self) -> &'static Tables {
        self.tables.get_or_init(|| {
            unpack(self.packed, self.unpacked_len).unwrap_or_else(|| {
                log::warn!("the {} string catalog could not be read; it shows English", self.code);
                Tables::default()
            })
        })
    }
}

/// Decode a packed catalog: a whole Brotli stream of exactly `len` bytes, then four tables of
/// rows (see build.rs `table`). The text lives as long as the program, like the baked-in strings
/// it replaces.
fn unpack(packed: &[u8], len: usize) -> Option<Tables> {
    let raw = crate::packed::unpack(packed, len)?;
    let raw: &'static [u8] = Vec::leak(raw);
    let mut at = 0;
    let mut tables = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for rows in &mut tables {
        let count = u32_at(raw, &mut at)?;
        for _ in 0..count {
            let key = text_at(raw, &mut at)??;
            let tag = *raw.get(at)?;
            at += 1;
            let text = match tag {
                0 => Text::Plain(text_at(raw, &mut at)??),
                1 => {
                    let (one, few, many) = (text_at(raw, &mut at)?, text_at(raw, &mut at)?, text_at(raw, &mut at)?);
                    let other = text_at(raw, &mut at)??;
                    Text::Plural(Box::leak(Box::new(Forms { one, few, many, other })))
                }
                _ => return None,
            };
            rows.push((key, text));
        }
    }
    let [ui, commands, menu, engine] = tables;
    (at == raw.len()).then_some(Tables { ui, commands, menu, engine })
}

fn u32_at(raw: &[u8], at: &mut usize) -> Option<u32> {
    let bytes = raw.get(*at..*at + 4)?;
    *at += 4;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

/// A string (`Some(None)` for an absent plural form), or `None` when the data is malformed.
fn text_at(raw: &'static [u8], at: &mut usize) -> Option<Option<&'static str>> {
    let len = u32_at(raw, at)?;
    if len == u32::MAX {
        return Some(None);
    }
    let bytes = raw.get(*at..*at + usize::try_from(len).ok()?)?;
    *at += bytes.len();
    std::str::from_utf8(bytes).ok().map(Some)
}

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Index into [`LANGS`] of the language the UI shows (0: English).
static CURRENT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The [`LANGS`] index lookups on this thread use instead of [`CURRENT`], while [`in_english`]
    /// builds a text or a test runs in a language of its own.
    static INSTEAD: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The [`LANGS`] index lookups use: the UI language's, or the one this thread asked for.
fn active() -> usize {
    INSTEAD.get().unwrap_or_else(|| CURRENT.load(Ordering::Relaxed))
}

/// Puts back the language this thread used before.
pub(crate) struct LanguageGuard(Option<usize>);

impl Drop for LanguageGuard {
    fn drop(&mut self) {
        INSTEAD.set(self.0);
    }
}

/// `text` built with every lookup on this thread in English: what the control channel reports for
/// a message the window shows translated.
pub(crate) fn in_english<T>(text: impl FnOnce() -> T) -> T {
    let _guard = LanguageGuard(INSTEAD.replace(Some(0)));
    text()
}

/// Override the UI language on the current test thread only so parallel tests stay on English.
#[cfg(test)]
pub(crate) fn scoped_test_language(pref: &str) -> LanguageGuard {
    LanguageGuard(INSTEAD.replace(Some(resolve(pref, None))))
}

/// The languages the UI can show, English first.
pub fn languages() -> &'static [Lang] {
    LANGS
}

/// The language the UI shows.
pub fn current() -> Option<&'static Lang> {
    LANGS.get(active())
}

/// Whether the language the UI shows is written right to left, so the window mirrors.
pub fn right_to_left() -> bool {
    current().is_some_and(|l| writes_right_to_left(l.code))
}

/// Whether language `code` ("ar", "he-IL"…) is written right to left: Arabic, Hebrew, Persian,
/// Urdu, Pashto, Sindhi, Kurdish (Sorani), Uyghur, Dhivehi and Yiddish.
fn writes_right_to_left(code: &str) -> bool {
    let base = code.split(['-', '_']).next().unwrap_or("");
    ["ar", "he", "fa", "ur", "ps", "sd", "ckb", "ug", "dv", "yi"].iter().any(|rtl| rtl.eq_ignore_ascii_case(base))
}

/// The decimal separator language `code` ("de", "pt-BR"…) writes numbers with: a comma where its
/// usual (CLDR) number format has one, else a point. Digits stay Western.
pub fn decimal_separator(code: &str) -> char {
    let base = code.split(['-', '_']).next().unwrap_or("");
    let comma = ["bs", "cs", "de", "es", "fi", "fr", "id", "it", "ka", "nl", "pl", "pt", "ru", "sv", "tr", "vi"];
    // Latin American Spanish writes a point (es-419, es-MX), Spain's Spanish a comma.
    let latin_american =
        base.eq_ignore_ascii_case("es") && code.split(['-', '_']).skip(1).any(|t| LATIN_AMERICA.iter().any(|r| r.eq_ignore_ascii_case(t)));
    if !latin_american && comma.iter().any(|c| c.eq_ignore_ascii_case(base)) { ',' } else { '.' }
}

/// `text` (numbers written the code's way, with a decimal point) as language `code` shows them:
/// each point between two digits becomes its [`decimal_separator`]. Text in brackets is left as
/// written (CSS such as `rgba(0, 0, 0, 0.5)`, where a comma already separates the values).
pub fn local_numbers_in(text: &str, code: &str) -> String {
    let sep = decimal_separator(code);
    if sep == '.' {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut depth = 0usize;
    let digit = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(char::is_ascii_digit);
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '.' if depth == 0 && digit(i.checked_sub(1)) && digit(Some(i + 1)) => {
                out.push(sep);
                continue;
            }
            _ => {}
        }
        out.push(c);
    }
    out
}

/// [`local_numbers_in`] the language the UI shows. What is saved, copied or sent over the control
/// channel keeps its decimal point: this is for display only.
pub fn local_numbers(text: &str) -> String {
    local_numbers_in(text, current_code())
}

/// The code of the language the UI shows ("en" when none is set).
pub fn current_code() -> &'static str {
    current().map_or("en", |l| l.code)
}

/// Show the language of `pref` (a language code, or "system" for `system`, the OS or browser
/// languages, most preferred first and comma-separated). Unknown languages show English.
pub fn set(pref: &str, system: Option<&str>) {
    CURRENT.store(resolve(pref, system), Ordering::Relaxed);
}

/// The [`LANGS`] index for a preference: the first language in it the UI has, else English.
fn resolve(pref: &str, system: Option<&str>) -> usize {
    let want = if pref.is_empty() || pref == "system" { system.unwrap_or("en") } else { pref };
    want.split(',').find_map(resolve_one).unwrap_or(0)
}

/// Regions whose Spanish reads the Latin American catalog (es-419): Latin America and the US.
const LATIN_AMERICA: &[&str] =
    &["419", "AR", "BO", "CL", "CO", "CR", "CU", "DO", "EC", "GT", "HN", "MX", "NI", "PA", "PE", "PR", "PY", "SV", "US", "UY", "VE"];

/// The [`LANGS`] index for one tag: the exact tag ("pt-BR"), else its base language ("es" for
/// "es_ES.UTF-8"), else a regional catalog of that language ("pt-BR" for "pt-PT"); Latin American
/// Spanish ("es-MX") reads es-419. A Chinese tag reads Traditional (zh-Hant) for `Hant`, `TW`, `HK`
/// or `MO` and Simplified (zh-Hans) otherwise; an explicit `Hans` always reads Simplified. A
/// language the UI can't draw (CJK on the web without CJK faces built in) doesn't count.
fn resolve_one(want: &str) -> Option<usize> {
    let tag = want.trim().split(['.', '@']).next().unwrap_or("").replace('_', "-");
    let raw_base = tag.split('-').next().unwrap_or("");
    // Map the obsolete ISO 639-1 tag `iw` (still emitted by older Java/Android locales) to `he`.
    let base = if raw_base.eq_ignore_ascii_case("iw") { "he" } else { raw_base };
    let has = |subtags: &[&str]| tag.split('-').skip(1).any(|t| subtags.iter().any(|s| s.eq_ignore_ascii_case(t)));
    let zh = |code: &str| {
        LANGS.iter().position(|l| l.code.eq_ignore_ascii_case(code)).filter(|i| LANGS.get(*i).is_some_and(|l| crate::cjk::can_show(l.code)))
    };
    if base.eq_ignore_ascii_case("zh") {
        let traditional = has(&["Hant"]) || (!has(&["Hans"]) && has(&["TW", "HK", "MO"]));
        return zh(if traditional { "zh-Hant" } else { "zh-Hans" });
    }
    let find = |t: &str| LANGS.iter().position(|l| l.code.eq_ignore_ascii_case(t));
    let alias = (base.eq_ignore_ascii_case("es") && has(LATIN_AMERICA)).then(|| find("es-419")).flatten();
    let regional = || LANGS.iter().position(|l| !base.is_empty() && l.code.split('-').next().is_some_and(|b| b.eq_ignore_ascii_case(base)));
    alias.or_else(|| find(&tag)).or_else(|| find(base)).or_else(regional).filter(|i| LANGS.get(*i).is_some_and(|l| crate::cjk::can_show(l.code)))
}

/// Look `key` up in one of the sorted catalog tables.
fn find(table: &'static [(&'static str, Text)], key: &str) -> Option<&'static Text> {
    table.binary_search_by(|(k, _)| (*k).cmp(key)).ok().and_then(|i| table.get(i)).map(|(_, t)| t)
}

/// Language `lang`, the catalog it overlays ("es" under "es-419"), then English.
fn chain(lang: usize) -> impl Iterator<Item = &'static Lang> {
    let parent = LANGS.get(lang).map_or(0, |l| l.parent);
    [lang, parent, 0].into_iter().filter_map(|i| LANGS.get(i))
}

/// `key`'s entry in language `lang`, else in the catalog it overlays, else in English.
fn lookup(lang: usize, key: &str) -> Option<&'static Text> {
    chain(lang).find_map(|l| find(l.ui(), key))
}

/// The UI string for `key` (its English text) in the current language. One English text that needs
/// two translations gets a context after `|` ("Fill|sizing"); the English catalog maps it back.
pub fn tr(key: &str) -> &str {
    try_tr(key).unwrap_or(key)
}

/// [`tr`] for text that comes from data and may have no catalog entry (an importer's notes, say):
/// `None` when the catalog doesn't have it.
pub fn try_tr(key: &str) -> Option<&str> {
    try_tr_in(active(), key)
}

/// [`try_tr`] in language `lang`.
fn try_tr_in(lang: usize, key: &str) -> Option<&'static str> {
    match lookup(lang, key)? {
        Text::Plain(s) | Text::Plural(Forms { other: s, .. }) => Some(s),
    }
}

/// Mark a key for the catalog where the lookup happens later (`tr(label)` at display time), e.g. in
/// a `const` table.
pub const fn tr_noop(key: &str) -> &str {
    key
}

/// [`tr`] with `{name}` placeholders filled from `args`.
pub fn trf(key: &str, args: &[(&str, &dyn Display)]) -> String {
    fill(tr(key), args)
}

/// The plural form of `key` (its English "other" form) for count `n`, with `{n}` and `args` filled.
pub fn trn(key: &str, n: usize, args: &[(&str, &dyn Display)]) -> String {
    let lang = active();
    let text = counted(lang, key, n);
    let mut all: Vec<(&str, &dyn Display)> = vec![("n", &n)];
    all.extend_from_slice(args);
    fill(text, &all)
}

/// [`trn`] for a decimal count, written with at most `decimals` fraction digits and no trailing
/// zeros ("1.5 seconds", "30 seconds") in the UI language's decimal separator. The plural form
/// follows CLDR's rule for the number as written: 1.5 takes Czech's `many`, Russian's `other` and
/// French's `one`; a count written without a fraction takes the integer rule of [`trn`].
pub fn trn_decimal(key: &str, n: f64, decimals: usize, args: &[(&str, &dyn Display)]) -> String {
    decimal_in(active(), key, n, decimals, args)
}

/// [`trn_decimal`] in language `lang` (an index into [`LANGS`]).
fn decimal_in(lang: usize, key: &str, n: f64, decimals: usize, args: &[(&str, &dyn Display)]) -> String {
    let count = Decimal::new(n, decimals);
    let text = counted_by(lang, key, |code| count.plural(code));
    let shown = local_numbers_in(&count.text, LANGS.get(lang).map_or("en", |l| l.code));
    let mut all: Vec<(&str, &dyn Display)> = vec![("n", &shown)];
    all.extend_from_slice(args);
    fill(text, &all)
}

/// Pick a plural using the catalog that supplies the text: an English fallback keeps English's
/// rule, even when the selected language is Russian.
fn counted(lang: usize, key: &str, n: usize) -> &str {
    counted_by(lang, key, |code| plural(code, n as u64))
}

/// [`counted`] with the plural category `rule` gives for the supplying catalog's language code.
fn counted_by(lang: usize, key: &str, rule: impl Fn(&str) -> Plural) -> &str {
    chain(lang)
        .find_map(|l| {
            find(l.ui(), key).map(|text| match text {
                Text::Plain(s) => *s,
                Text::Plural(Forms { one, few, many, other }) => match rule(l.code) {
                    Plural::One => one.unwrap_or(other),
                    Plural::Few => few.unwrap_or(other),
                    Plural::Many => many.unwrap_or(other),
                    Plural::Other => other,
                },
            })
        })
        .unwrap_or(key)
}

#[derive(Debug, PartialEq, Eq)]
enum Plural {
    One,
    Few,
    Many,
    Other,
}

/// CLDR integer rules. Existing one/other catalogs may omit the extra forms.
fn plural(code: &str, n: u64) -> Plural {
    match code {
        "cs" if n == 1 => Plural::One,
        "cs" if (2..=4).contains(&n) => Plural::Few,
        "cs" => Plural::Other,
        "pl" if n == 1 => Plural::One,
        "ru" if n % 10 == 1 && n % 100 != 11 => Plural::One,
        "ru" | "pl" if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => Plural::Few,
        "ru" | "pl" => Plural::Many,
        "bs" if n % 10 == 1 && n % 100 != 11 => Plural::One,
        "bs" if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) => Plural::Few,
        "bs" => Plural::Other,
        "ja" | "ko" | "th" | "zh-Hans" | "zh-Hant" | "vi" => Plural::Other,
        "fr" | "es" | "es-419" | "pt-BR" if n != 0 && n.is_multiple_of(1_000_000) => Plural::Many,
        "fr" | "pt-BR" | "hi" | "fa" if n <= 1 => Plural::One,
        _ if n == 1 => Plural::One,
        _ => Plural::Other,
    }
}

/// A decimal count as [`trn_decimal`] writes it, with CLDR's plural operands: `i` the integer
/// digits, `v` how many fraction digits are written, `f` those digits as a number (1.25: 1, 2, 25).
#[derive(Debug)]
struct Decimal {
    text: String,
    /// `(i, v, f)`, or `None` for a count that isn't a number (NaN, infinity).
    operands: Option<(u64, usize, u64)>,
}

impl Decimal {
    /// `n` rounded to `decimals` fraction digits (at most 9), trailing zeros dropped.
    fn new(n: f64, decimals: usize) -> Self {
        if !n.is_finite() {
            return Self { text: n.to_string(), operands: None };
        }
        let mut text = format!("{n:.*}", decimals.min(9));
        if text.contains('.') {
            text.truncate(text.trim_end_matches('0').trim_end_matches('.').len());
        }
        if text == "-0" {
            text = "0".into();
        }
        let digits = text.trim_start_matches('-');
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        let i = int.parse().unwrap_or(u64::MAX);
        let f = frac.parse().unwrap_or(0);
        Self { operands: Some((i, frac.len(), f)), text }
    }

    fn plural(&self, code: &str) -> Plural {
        self.operands.map_or(Plural::Other, |(i, v, f)| decimal_plural(code, i, v, f))
    }
}

/// CLDR rules for a count written with `v` fraction digits (operands as in [`Decimal`]). Without a
/// fraction it is [`plural`]'s integer rule, whole millions taking French, Spanish and Portuguese
/// `many`. With one: Czech takes `many`; Bosnian picks by the fraction digits (1.1 one, 1.2 few,
/// 1.5 other); French and Brazilian Portuguese take `one` below 2; Hindi, Bengali and Hebrew take
/// `one` below 1; Persian takes `one` when its integer part is 0 (CLDR: `i = 0 or n = 1`, which
/// with a fraction is `i = 0`); everything else, Russian and Polish included, takes `other`.
fn decimal_plural(code: &str, i: u64, v: usize, f: u64) -> Plural {
    if v == 0 {
        return plural(code, i);
    }
    match code {
        "cs" => Plural::Many,
        "bs" if f % 10 == 1 && f % 100 != 11 => Plural::One,
        "bs" if (2..=4).contains(&(f % 10)) && !(12..=14).contains(&(f % 100)) => Plural::Few,
        "fr" | "pt-BR" if i <= 1 => Plural::One,
        "hi" | "bn" | "he" | "fa" if i == 0 => Plural::One,
        _ => Plural::Other,
    }
}

// French, Spanish (es-419 too) and Brazilian Portuguese take CLDR's `many` for whole millions
// (1,000,000, 2,000,000; not 1,000,001), where their catalogs write "{n} de …". Czech supplies separate few forms; Russian and Polish supply few/many forms;
// Bosnian takes Russian's one and few and reads "other" for the rest (CLDR has no "many" there).

/// Whether count `n` takes the "one" form: 0 and 1 in French, Brazilian Portuguese, Hindi and Persian, never in
/// Japanese, Korean, Thai, Chinese and Vietnamese (no plural forms: always "other"), 1 elsewhere (CLDR's integer rules).
#[cfg(test)]
fn plural_one(lang: usize, n: usize) -> bool {
    plural(LANGS.get(lang).map_or("en", |l| l.code), n as u64) == Plural::One
}

/// Replace each `{name}` in `text` with its argument, in one pass (an argument's own braces stay).
fn fill(text: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let (before, tail) = rest.split_at(open);
        out.push_str(before);
        let arg = tail.find('}').and_then(|close| {
            let name = tail.get(1..close)?;
            args.iter().find(|(k, _)| *k == name).map(|(_, v)| (close, v))
        });
        match arg {
            Some((close, v)) => {
                out.push_str(&v.to_string());
                rest = tail.get(close + 1..).unwrap_or("");
            }
            None => {
                out.push('{');
                rest = tail.get(1..).unwrap_or("");
            }
        }
    }
    out.push_str(rest);
    out
}

/// An engine error as the UI shows it (a toast): a refusal with a stable key
/// ([`EngineError::refusal`](figcraft_engine::EngineError::refusal)) in the current language, its
/// command id and batch step kept; any other error, and a key no catalog translates, reads the
/// engine's English. What the CLI, MCP and the control channel return stays `e.to_string()`.
pub fn engine_error(e: &figcraft_engine::EngineError) -> String {
    engine_error_in(active(), e)
}

/// [`engine_error`] in language `lang`.
fn engine_error_in(lang: usize, e: &figcraft_engine::EngineError) -> String {
    let Some(r) = e.refusal() else { return own_error_in(lang, e.to_string()) };
    let tr = |key| try_tr_in(lang, key).unwrap_or(key);
    let why = reason_in(lang, r.key).unwrap_or(r.english);
    let [refused, at_step] = ENGINE_FRAMES;
    let why = match r.step {
        Some(step) => fill(tr(at_step), &[("step", &step), ("why", &why)]),
        None => why.to_string(),
    };
    fill(tr(refused), &[("command", &r.command), ("why", &why)])
}

/// `english`, an error that is no refusal, in language `lang` when it is one of the UI's own texts.
fn own_error_in(lang: usize, english: String) -> String {
    use crate::menus::SVG_OVER_LIMIT;
    let bytes = SVG_OVER_LIMIT.split_once("{bytes}").and_then(|(before, after)| english.strip_prefix(before)?.strip_suffix(after));
    if let Some(bytes) = bytes {
        return fill(try_tr_in(lang, SVG_OVER_LIMIT).unwrap_or(SVG_OVER_LIMIT), &[("bytes", &bytes)]);
    }
    try_tr_in(lang, &english).map(str::to_string).unwrap_or(english)
}

/// A refusal's reason on its own (the engine's English `english`, a read-only file's reason say)
/// in the current language: by its stable key in [`figcraft_engine::MESSAGES`], else `english`.
pub fn engine_reason(english: &str) -> &str {
    engine_reason_in(active(), english)
}

/// [`engine_reason`] in language `lang`.
fn engine_reason_in(lang: usize, english: &str) -> &str {
    let key = figcraft_engine::MESSAGES.iter().find(|(_, e)| *e == english).map(|(k, _)| *k);
    key.and_then(|k| reason_in(lang, k)).unwrap_or(english)
}

/// The `[engine]` text of refusal key `key` in language `lang` (or the catalog it overlays).
fn reason_in(lang: usize, key: &str) -> Option<&'static str> {
    match chain(lang).find_map(|l| find(l.engine(), key))? {
        Text::Plain(s) | Text::Plural(Forms { other: s, .. }) => Some(s),
    }
}

/// The UI keys [`engine_error`] puts a refusal's reason in, worded as the engine's English
/// ([`EngineError::Disabled`](figcraft_engine::EngineError::Disabled) and its batch step).
const ENGINE_FRAMES: [&str; 2] = ["command `{command}` is not available right now: {why}", "step {step}: {why}"];

/// A command's label in the current language: the catalog's by command id, else `english` (the
/// engine's label).
pub fn command<'a>(id: &str, english: &'a str) -> Cow<'a, str> {
    label(false, id, english)
}

/// A main-menu item's label: the catalog's menu wording for the id, else the command's. An English
/// label ending in "…" (opens a dialog) keeps it.
pub fn menu_item<'a>(id: &str, english: &'a str) -> Cow<'a, str> {
    label(true, id, english)
}

/// A command's or menu item's label: the catalog wording from `chain`, keeping a dialog's trailing
/// ellipsis when the English label has one.
fn label<'a>(menu: bool, id: &str, english: &'a str) -> Cow<'a, str> {
    let text = chain(active()).find_map(|l| menu.then(|| find(l.menu(), id)).flatten().or_else(|| find(l.commands(), id)));
    match text {
        Some(Text::Plain(s) | Text::Plural(Forms { other: s, .. })) if english.ends_with('…') && !s.ends_with('…') => Cow::Owned(format!("{s}…")),
        Some(Text::Plain(s) | Text::Plural(Forms { other: s, .. })) => Cow::Borrowed(s),
        None => Cow::Borrowed(english),
    }
}

#[cfg(test)]
mod tests;
