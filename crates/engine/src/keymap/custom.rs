//! The user's own shortcuts: keys chosen in the Keyboard shortcuts panel (or with `pref.shortcut`)
//! replace a command's default keys on every platform and are kept in the preferences. The keymap
//! answers with them wherever it answers with the defaults (menus, tooltips, the canvas, the
//! control channel), so a key is still defined in one place.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError, RwLock};

use serde_json::{Value, json};

use super::{Binding, Context, Group, KEYS, NAMED, Platform, Scope, bindings, display, parse, same_mods};
use crate::cmd::CommandSpec;
use crate::params::{boolean, get, req_string};
use crate::{Result, Session, bad, spec};

/// The most keys one command takes.
pub const MAX_KEYS: usize = 4;

/// The most commands the preferences keep keys for (more than there are commands).
const MAX_ENTRIES: usize = 4096;

type Table = RwLock<Vec<&'static Binding>>;

/// The bindings the user chose, one per command they changed.
#[cfg(not(test))]
static CUSTOM: Table = RwLock::new(Vec::new());

#[cfg(test)]
thread_local! {
    // Tests run side by side on threads: each keeps its own keys, so one test's rebinding never
    // reaches another's lookups.
    static CUSTOM: Table = const { RwLock::new(Vec::new()) };
}

#[cfg(not(test))]
fn with_table<R>(f: impl FnOnce(&Table) -> R) -> R {
    f(&CUSTOM)
}

#[cfg(test)]
fn with_table<R>(f: impl FnOnce(&Table) -> R) -> R {
    CUSTOM.with(f)
}

/// The user's bindings, one per command whose keys they changed (`[]` keys: they took them away).
pub fn custom() -> Vec<&'static Binding> {
    with_table(|t| t.read().unwrap_or_else(PoisonError::into_inner).clone())
}

/// Every binding in force: the user's own, then the defaults of the commands they left alone.
pub fn active() -> impl Iterator<Item = &'static Binding> {
    let custom = custom();
    let own = custom.clone();
    custom.into_iter().chain(KEYS.iter().filter(move |b| !own.iter().any(|c| c.id == b.id)))
}

/// Whether the user changed `id`'s keys.
pub fn is_custom(id: &str) -> bool {
    custom().iter().any(|c| c.id == id)
}

/// Use `keys` (the preferences' `shortcuts`: command id to its keys, `[]` for none) from now on.
/// Entries naming no command, and lists none of whose keys parse, are left out (and stay in the
/// preferences for a later version that knows them).
pub fn set_custom(keys: &BTreeMap<String, Vec<String>>) {
    let list = keys
        .iter()
        .filter_map(|(id, keys)| {
            let id = command_id(id)?;
            let mut own: Vec<String> = Vec::new();
            for k in keys.iter().filter_map(|k| canonical(k)) {
                if own.len() < MAX_KEYS && !own.contains(&k) {
                    own.push(k);
                }
            }
            (keys.is_empty() || !own.is_empty()).then(|| intern(id, &own))
        })
        .collect();
    with_table(|t| *t.write().unwrap_or_else(PoisonError::into_inner) = list);
}

/// Reads the preferences' `shortcuts` leniently: what isn't a map of lists of texts is dropped, so
/// a settings file edited by hand never costs the other preferences.
pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<BTreeMap<String, Vec<String>>, D::Error> {
    use serde::Deserialize as _;
    let v = Value::deserialize(d)?;
    let Some(map) = v.as_object() else { return Ok(BTreeMap::new()) };
    let keys = |v: &Value| Some(v.as_array()?.iter().filter_map(|k| k.as_str().map(str::to_string)).take(MAX_KEYS).collect());
    Ok(map.iter().filter_map(|(id, v)| Some((id.clone(), keys(v)?))).take(MAX_ENTRIES).collect())
}

/// The id as the registry, the menus or the keymap spell it (`None`: no such command).
pub fn command_id(id: &str) -> Option<&'static str> {
    KEYS.iter().map(|b| b.id).chain(crate::catalog::items().map(|m| m.id)).find(|x| *x == id).or_else(|| crate::find_command(id).map(|c| c.id))
}

/// The tab a command without a default key shows in: the one most of the keys of its family
/// (`edit.`, `view.`…) are in.
fn home_group(id: &str) -> Group {
    let family = |s: &'static str| s.split('.').next().unwrap_or(s);
    let mine = id.split('.').next().unwrap_or(id);
    let count = |g: Group| KEYS.iter().filter(|b| b.group == g && family(b.id) == mine).count();
    Group::ALL.into_iter().max_by_key(|g| (count(*g), std::cmp::Reverse(*g as u8))).unwrap_or(Group::Essential)
}

/// One binding per distinct (command, keys), made once.
// shortcut: each distinct list of keys a command is given stays allocated for the process's life
// (a few hundred bytes per change in the panel); move to owned bindings if that ever matters.
fn intern(id: &'static str, keys: &[String]) -> &'static Binding {
    static MADE: Mutex<Vec<&'static Binding>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(b) = made.iter().find(|b| b.id == id && b.mac.iter().eq(keys.iter())) {
        return b;
    }
    let default = KEYS.iter().find(|b| b.id == id);
    let mac: Vec<&'static str> = keys.iter().map(|k| &*Box::leak(k.clone().into_boxed_str())).collect();
    let b: &'static Binding = Box::leak(Box::new(Binding {
        group: default.map_or_else(|| home_group(id), |d| d.group),
        id,
        label: default.map_or("", |d| d.label),
        mac: Box::leak(mac.into_boxed_slice()),
        other: &[],
        context: default.map_or(Context::Canvas, |d| d.context),
        scope: default.map_or(Scope::Any, |d| d.scope),
    }));
    made.push(b);
    b
}

/// `spec` written the way the preferences keep it: modifiers in the order `Ctrl+Alt+Shift+Cmd`,
/// then the key (`Shift+/` for `?`). `None`: not a key.
pub fn canonical(spec: &str) -> Option<String> {
    let (m, key) = parse(spec.trim())?;
    let key = match NAMED.iter().find(|n| n.eq_ignore_ascii_case(key)) {
        Some(named) => (*named).to_string(),
        None if key.chars().count() == 1 => key.to_ascii_uppercase(),
        None => key.to_string(),
    };
    let mut out = String::new();
    for (on, name) in [(m.ctrl, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+"), (m.cmd, "Cmd+")] {
        if on {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

/// Keys the canvas keeps for moving around and the panels for focus: Escape and Tab, and the
/// arrows, Space, Enter and digits without Cmd, Ctrl or Alt (nudging, panning, placing, opacity).
pub fn reserved(spec: &str) -> bool {
    let Some((m, key)) = parse(spec) else { return false };
    let plain = !(m.cmd || m.ctrl || m.alt);
    matches!(key, "Escape" | "Tab")
        || (plain
            && (matches!(key, "Space" | "Enter" | "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown") || key.chars().all(|c| c.is_ascii_digit())))
}

fn same_chord(a: &str, b: &str, platform: Platform) -> bool {
    match (parse(a), parse(b)) {
        (Some((ma, ka)), Some((mb, kb))) => ka.eq_ignore_ascii_case(kb) && same_mods(platform, ma, mb),
        _ => false,
    }
}

fn overlap(a: Context, b: Context) -> bool {
    a == b || a == Context::Both || b == Context::Both
}

/// Where `id`'s keys work: its context and the files it runs in.
fn reach(id: &str) -> (Context, Scope) {
    KEYS.iter().find(|b| b.id == id).map_or((Context::Canvas, Scope::Any), |b| (b.context, b.scope))
}

/// Whether the keys of `a` and `b` work in a context and a file in common, so one chord cannot
/// run both.
fn live_together(a: &str, b: &str) -> bool {
    let ((ca, sa), (cb, sb)) = (reach(a), reach(b));
    overlap(ca, cb) && sa.overlaps(sb)
}

/// The other commands `spec` already runs on `platform` where `id`'s keys work (in the same
/// context and the same files).
pub fn holders(id: &str, spec: &str, platform: Platform) -> Vec<&'static str> {
    let (context, scope) = reach(id);
    let mut out = Vec::new();
    for b in active().filter(|b| b.id != id && overlap(b.context, context) && b.scope.overlaps(scope)) {
        if b.keys(platform).iter().any(|k| same_chord(k, spec, platform)) && !out.contains(&b.id) {
            out.push(b.id);
        }
    }
    out
}

/// A command's default keys on `platform`, as the preferences write them.
fn defaults(id: &str, platform: Platform) -> Vec<String> {
    KEYS.iter().filter(|b| b.id == id).flat_map(|b| b.keys(platform)).filter_map(|k| canonical(k)).collect()
}

/// Give `id` these keys in the preferences and the keymap (its defaults: the entry goes).
fn store(s: &mut Session, id: &str, keys: Vec<String>) {
    if keys == defaults(id, Platform::current()) {
        s.prefs.shortcuts.remove(id);
    } else {
        s.prefs.shortcuts.insert(id.to_string(), keys);
    }
    set_custom(&s.prefs.shortcuts);
}

/// What `pref.shortcut` answers about `id`.
fn state(id: &str) -> Value {
    let platform = Platform::current();
    let keys: Vec<String> = bindings(id, platform).filter_map(canonical).collect();
    let shown: Vec<String> = keys.iter().map(|k| display(k, platform)).collect();
    json!({"id": id, "keys": keys, "shown": shown, "default": defaults(id, platform), "custom": is_custom(id)})
}

/// The `keys` parameter: key texts, written the preferences' way, each once.
fn read_keys(v: &Value) -> Result<Vec<String>> {
    const CMD: &str = "pref.shortcut";
    let list = v.as_array().ok_or_else(|| bad(CMD, "`keys` must be a list of keys such as [\"Shift+Cmd+L\"] ([] for none)"))?;
    if list.len() > MAX_KEYS {
        return Err(bad(CMD, format!("a command takes at most {MAX_KEYS} keys")));
    }
    let mut keys = Vec::new();
    for k in list {
        let text = k.as_str().unwrap_or_default();
        let key = canonical(text).ok_or_else(|| bad(CMD, format!("`{text}` is not a key (write it like Shift+Cmd+L)")))?;
        if reserved(&key) {
            return Err(bad(
                CMD,
                format!(
                    "`{key}` stays with the canvas and the panels (Escape and Tab, and arrows, Space, Enter and digits without Cmd, Ctrl or Alt)"
                ),
            ));
        }
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

/// `pref.shortcut`: read, change or reset one command's keys.
fn shortcut(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pref.shortcut";
    let asked = req_string(CMD, p, "id")?;
    let id = command_id(&asked).ok_or_else(|| bad(CMD, format!("`{asked}` is not a command")))?;
    if boolean(p, "reset") == Some(true) {
        if s.prefs.shortcuts.remove(id).is_some() {
            set_custom(&s.prefs.shortcuts);
            s.prefs_unsaved = true;
        }
        return Ok(state(id));
    }
    let Some(v) = get(p, "keys") else { return Ok(state(id)) };
    let keys = read_keys(v)?;
    let platform = Platform::current();
    let taken: Vec<(&String, Vec<&'static str>)> = keys.iter().map(|k| (k, holders(id, k, platform))).filter(|(_, h)| !h.is_empty()).collect();
    if boolean(p, "replace") != Some(true)
        && let Some((key, owners)) = taken.first()
    {
        let names: Vec<&str> = owners.iter().map(|o| active().find(|b| b.id == *o).map_or(*o, |b| b.title().trim_end_matches('…'))).collect();
        return Err(bad(CMD, format!("`{key}` is the shortcut of {}; pass replace: true to take it from them", names.join(", "))));
    }
    for (key, owners) in &taken {
        for owner in owners {
            let left: Vec<String> = bindings(owner, platform).filter(|k| !same_chord(k, key, platform)).filter_map(canonical).collect();
            store(s, owner, left);
        }
    }
    store(s, id, keys);
    s.prefs_unsaved = true;
    Ok(state(id))
}

/// What a shortcuts file says it is (`pref.shortcutsExport` writes it, `pref.shortcutsImport` reads it).
const FILE_FORMAT: &str = "figcraft.shortcuts";

/// The version of the shortcuts file written now.
const FILE_VERSION: u64 = 1;

/// The largest shortcuts file read, from a path or given as text or an object: far more than every
/// command's keys take.
pub const MAX_FILE: u64 = 1 << 20;

/// Why a shortcuts file of more than [`MAX_FILE`] bytes is refused.
fn too_large() -> crate::EngineError {
    bad("pref.shortcutsImport", format!("a shortcuts file is at most {} KiB", MAX_FILE >> 10))
}

/// Whether `v` written as JSON takes more than [`MAX_FILE`] bytes; counted as it is written, which
/// stops at the limit, so nothing the size of the input is made.
fn larger_than_a_file(v: &Value) -> bool {
    struct Count(u64);
    impl std::io::Write for Count {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0 += b.len() as u64;
            if self.0 > MAX_FILE { Err(std::io::Error::other("too large")) } else { Ok(b.len()) }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    serde_json::to_writer(Count(0), v).is_err()
}

/// Command id to its keys, as the preferences keep them.
type Keys = BTreeMap<String, Vec<String>>;

/// `keys` (the preferences' `shortcuts`) as a shortcuts file, the one `pref.shortcutsExport` writes
/// and `pref.shortcutsImport` reads.
pub fn file(keys: &Keys) -> Value {
    json!({"format": FILE_FORMAT, "version": FILE_VERSION, "shortcuts": keys})
}

/// `pref.shortcutsExport`: the user's own keys as a shortcuts file, written to `path` or returned.
fn export(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pref.shortcutsExport";
    let file = file(&s.prefs.shortcuts);
    let text = serde_json::to_string_pretty(&file).map_err(|e| bad(CMD, e.to_string()))?;
    let count = s.prefs.shortcuts.len();
    Ok(match crate::params::string(p, "path") {
        Some(path) => {
            crate::cmd::file::write(&path, text.as_bytes())?;
            json!({"path": path, "shortcuts": count})
        }
        None => json!({"text": text, "shortcuts": count}),
    })
}

/// The shortcuts file `pref.shortcutsImport` was given: the file as an object, as JSON text, or
/// read from `path`.
fn import_param(p: &Value) -> Result<Value> {
    const CMD: &str = "pref.shortcutsImport";
    let parse = |text: &str| serde_json::from_str::<Value>(text).map_err(|e| bad(CMD, format!("not a shortcuts file: {e}")));
    match (get(p, "shortcuts"), crate::params::string(p, "path")) {
        (Some(v @ Value::Object(_)), _) if larger_than_a_file(v) => Err(too_large()),
        (Some(v @ Value::Object(_)), _) => Ok(v.clone()),
        (Some(Value::String(text)), _) if text.len() as u64 > MAX_FILE => Err(too_large()),
        (Some(Value::String(text)), _) => parse(text),
        (Some(_), _) => Err(bad(CMD, "`shortcuts` must be the shortcuts file: an object or its JSON text")),
        (None, Some(path)) => {
            let bytes = crate::cmd::file::read_capped(&path, MAX_FILE)?;
            parse(&String::from_utf8_lossy(&bytes))
        }
        (None, None) => Err(bad(CMD, "pass `path` (a shortcuts file) or `shortcuts` (its contents)")),
    }
}

/// The keys a shortcuts file in `text` keeps, checked as `pref.shortcutsImport` checks them, with
/// the entries left out and why. Unlike that command it moves no key between commands: the file
/// is taken as the preferences' `shortcuts` were when it was written, so a command reset to a
/// default key another command now has stays reset. `Err`: not a shortcuts file at all.
pub fn read_kept(text: &str) -> std::result::Result<(Keys, Vec<String>), String> {
    if text.len() as u64 > MAX_FILE {
        return Err(too_large().to_string());
    }
    let v = serde_json::from_str::<Value>(text).map_err(|e| format!("not a shortcuts file: {e}"))?;
    read_file(&v)
}

/// A shortcuts file's entries, checked: each a command this version knows, with keys that parse
/// and aren't kept by the canvas (unless one of the command's own defaults), at most `MAX_KEYS` of them, and no key two commands share.
/// What is left out is said in the warnings. `Err`: not a shortcuts file at all.
fn read_file(v: &Value) -> std::result::Result<(Keys, Vec<String>), String> {
    let Some(file) = v.as_object() else { return Err("not a shortcuts file: expected a JSON object".into()) };
    if file.get("format").and_then(Value::as_str) != Some(FILE_FORMAT) {
        return Err(format!("not a shortcuts file: `format` must be \"{FILE_FORMAT}\""));
    }
    match file.get("version").and_then(Value::as_u64) {
        Some(v) if v <= FILE_VERSION => {}
        Some(v) => return Err(format!("this shortcuts file is version {v}; this version of FigCraft reads up to {FILE_VERSION}")),
        None => return Err("not a shortcuts file: `version` is missing".into()),
    }
    let Some(entries) = file.get("shortcuts").and_then(Value::as_object) else {
        return Err("not a shortcuts file: `shortcuts` must map command ids to lists of keys".into());
    };
    if entries.len() > MAX_ENTRIES {
        return Err(format!("a shortcuts file holds at most {MAX_ENTRIES} commands"));
    }
    let platform = Platform::current();
    let mut out = Keys::new();
    let mut warnings = Vec::new();
    for (asked, keys) in entries {
        let Some(id) = command_id(asked) else {
            warnings.push(format!("`{asked}` is not a command; left out"));
            continue;
        };
        let Some(list) = keys.as_array() else {
            warnings.push(format!("`{id}`: its keys must be a list; left out"));
            continue;
        };
        // A key the canvas keeps is still the command's own when it is one of its defaults (Shift+0
        // of Zoom to 100% once Cmd+0 went to another command): kept, as the panel keeps it.
        let own_defaults = defaults(id, platform);
        let mut own: Vec<String> = Vec::new();
        for k in list {
            let text = k.as_str().unwrap_or_default();
            let Some(key) = canonical(text) else {
                warnings.push(format!("`{id}`: `{text}` is not a key; left out"));
                continue;
            };
            if reserved(&key) && !own_defaults.iter().any(|d| same_chord(d, &key, platform)) {
                warnings.push(format!("`{id}`: `{key}` stays with the canvas and the panels; left out"));
                continue;
            }
            let shared = out.iter().find(|(other, keys)| live_together(id, other) && keys.iter().any(|x| same_chord(x, &key, platform)));
            if let Some((other, _)) = shared {
                warnings.push(format!("`{id}`: `{key}` is already `{other}`'s in this file; left out"));
                continue;
            }
            if own.contains(&key) {
                continue;
            }
            if own.len() == MAX_KEYS {
                warnings.push(format!("`{id}`: a command takes at most {MAX_KEYS} keys; `{key}` left out"));
            } else {
                own.push(key);
            }
        }
        // A command whose keys were all left out keeps its defaults, rather than losing them.
        if list.is_empty() || !own.is_empty() {
            out.insert(id.to_string(), own);
        }
    }
    Ok((out, warnings))
}

/// `pref.shortcutsImport`: the keys of a shortcuts file in place of the user's own; a key a
/// command left alone has by default goes to the file's command.
fn import(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pref.shortcutsImport";
    let (keys, warnings) = read_file(&import_param(p)?).map_err(|e| bad(CMD, e))?;
    let platform = Platform::current();
    s.prefs.shortcuts = keys.clone();
    set_custom(&s.prefs.shortcuts);
    for (id, own) in &keys {
        for key in own {
            for owner in holders(id, key, platform) {
                let left: Vec<String> = bindings(owner, platform).filter(|k| !same_chord(k, key, platform)).filter_map(canonical).collect();
                store(s, owner, left);
            }
        }
        // Its own defaults: nothing to keep.
        if s.prefs.shortcuts.get(id.as_str()).is_some_and(|k| *k == defaults(id, platform)) {
            s.prefs.shortcuts.remove(id.as_str());
        }
    }
    set_custom(&s.prefs.shortcuts);
    s.prefs_unsaved = true;
    Ok(json!({"shortcuts": s.prefs.shortcuts.len(), "warnings": warnings}))
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "pref.shortcut",
            "Change a shortcut",
            "{id (a command id), keys? ([\"Shift+Cmd+L\"]: the command's keys from now on, in the keymap's notation where Cmd is Ctrl on Windows and Linux; []: none), reset? (true: back to its default keys), replace? (true: a key another command has is taken from it; without it such a key is refused and the error names the command)} → {id, keys, shown (as this platform writes them), default, custom}: kept in the preferences; menus, tooltips and the canvas use the new keys at once. Neither keys nor reset: just read them",
            false,
            shortcut
        ),
        spec!(
            "pref.shortcutsReset",
            "Reset all shortcuts",
            "{}  every command back to its default keys → {reset (how many had their own)}",
            false,
            |s, _| {
                let reset = std::mem::take(&mut s.prefs.shortcuts).len();
                set_custom(&s.prefs.shortcuts);
                s.prefs_unsaved |= reset > 0;
                Ok(json!({"reset": reset}))
            }
        ),
        spec!(
            "pref.shortcutsExport",
            "Save shortcuts",
            "{path? (write the file there)}  the keys the user chose, as a shortcuts file ({format: \"figcraft.shortcuts\", version: 1, shortcuts: {command id: [keys]}}, the keymap's notation, [] for a command whose keys were taken away) → {text, shortcuts (how many commands)}, or {path, shortcuts} when written",
            false,
            export
        ),
        spec!(
            "pref.shortcutsImport",
            "Load shortcuts",
            "{path (a shortcuts file of at most 1 MiB, as pref.shortcutsExport writes it) | shortcuts (the file itself: an object or its JSON text)}  its keys replace the user's own (commands it doesn't name go back to their defaults; a default key it gives to another command is taken from the command that had it) → {shortcuts (how many commands have their own keys now), warnings (entries left out: unknown commands, keys that don't parse or that the canvas keeps, a key two commands share, more than 4 keys)}. A file that isn't a shortcuts file is refused and changes nothing",
            false,
            import
        ),
    ]
}
