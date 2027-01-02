//! Icon libraries (#1300): openly licensed icon sets downloaded on request, searched by name and
//! placed as vector layers at any size, in any colour and in any of the set's variants. Desktop
//! only.
//!
//! Each library is one pinned npm package archive. Its size and sha256 are checked before its icons
//! are saved as `<icons folder>/<library>/<variant>/<name>.svg`, with the library's licence
//! beside them. As with fonts, nothing is downloaded until the user allows it in the app's own
//! window ([`allow_downloads`], which is not a command). After that, agents can download too.
// shortcut: FigCraft's own folder and list. A suite-wide icon store belongs in craft-libs once a
// second app (deckcraft#1484) wants one.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use figcraft_color::Color;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::automation::file_access as fa;
use crate::cmd::CommandSpec;
use crate::fonts::Download;
use crate::params::{num, req_string, string};
use crate::{EngineError, Result, Session, bad, spec};

#[path = "icons_sketch.rs"]
pub mod sketch;

#[path = "icons_hugeicons.rs"]
mod hugeicons;

/// Read a single icon's vector data as SVG when the package doesn't ship standalone SVGs.
type ToSvg = fn(&[u8]) -> Option<String>;

/// An icon set: where its archive comes from and how its files map to variants and names.
pub struct Library {
    /// The id commands name it by.
    pub id: &'static str,
    pub name: &'static str,
    pub licence: &'static str,
    /// The first is the default.
    pub variants: &'static [&'static str],
    url: &'static str,
    size: u64,
    sha256: &'static str,
    /// An archive path → `<variant>/<name>.svg`, or None for a file that isn't an icon.
    place: fn(&str) -> Option<String>,
    to_svg: Option<ToSvg>,
}

const PHOSPHOR_WEIGHTS: [&str; 6] = ["regular", "thin", "light", "bold", "fill", "duotone"];

/// The libraries the Icons tab offers.
pub const LIBRARIES: [Library; 5] = [
    Library {
        id: "phosphor",
        name: "Phosphor Icons",
        licence: "MIT",
        variants: &PHOSPHOR_WEIGHTS,
        url: "https://registry.npmjs.org/@phosphor-icons/core/-/core-2.1.1.tgz",
        size: 1_443_064,
        sha256: "313332be6190b724da24107addd781799b48bf76b13963f24501112ffe1baadd",
        place: place_phosphor,
        to_svg: None,
    },
    Library {
        id: "bootstrap",
        name: "Bootstrap Icons",
        licence: "MIT",
        variants: &["regular", "fill"],
        url: "https://registry.npmjs.org/bootstrap-icons/-/bootstrap-icons-1.13.2.tgz",
        size: 883_452,
        sha256: "7b5960145e1ab14a49a117f96a9e5a54a94fdf07f21e302d9e4f88d73dd19f9c",
        place: place_bootstrap,
        to_svg: None,
    },
    Library {
        id: "hugeicons",
        name: "Hugeicons Free",
        licence: "MIT",
        variants: &["regular"],
        url: "https://registry.npmjs.org/@hugeicons/core-free-icons/-/core-free-icons-4.5.0.tgz",
        size: 13_566_589,
        sha256: "bf8d9738c585555670542a97794dbc437451fe7521c658e24c774765df16b942",
        place: hugeicons::place,
        to_svg: Some(hugeicons::svg),
    },
    Library {
        id: "tabler",
        name: "Tabler Icons",
        licence: "MIT",
        variants: &["regular", "fill"],
        url: "https://registry.npmjs.org/@tabler/icons/-/icons-3.62.0.tgz",
        size: 1_431_592,
        sha256: "f29993e2339f7ab57936494bcd9b9c498e00d5a81936f17e51c42cde1c542016",
        place: place_tabler,
        to_svg: None,
    },
    Library {
        id: "lucide",
        name: "Lucide",
        licence: "ISC, MIT",
        variants: &["regular"],
        url: "https://registry.npmjs.org/lucide-static/-/lucide-static-1.96.0.tgz",
        size: 8_365_302,
        sha256: "55faf332b704730797ac13af8158324f35ac6e700076f9850c537d342a21ee58",
        place: place_lucide,
        to_svg: None,
    },
];

/// `package/assets/<weight>/<name>-<weight>.svg` (`<name>.svg` for regular).
fn place_phosphor(path: &str) -> Option<String> {
    let (weight, file) = path.strip_prefix("package/assets/")?.split_once('/')?;
    let stem = file.strip_suffix(".svg")?;
    let name = if weight == "regular" { stem } else { stem.strip_suffix(weight)?.strip_suffix('-')? };
    (PHOSPHOR_WEIGHTS.contains(&weight) && is_name(name)).then(|| format!("{weight}/{name}.svg"))
}

/// `package/icons/<name>.svg`; `<name>-fill.svg` is `<name>`'s fill variant.
fn place_bootstrap(path: &str) -> Option<String> {
    let stem = path.strip_prefix("package/icons/")?.strip_suffix(".svg")?;
    let (variant, name) = stem.strip_suffix("-fill").map_or(("regular", stem), |base| ("fill", base));
    is_name(name).then(|| format!("{variant}/{name}.svg"))
}

/// The copies grouped by category aren't separate icons.
fn place_tabler(path: &str) -> Option<String> {
    let (style, file) = path.strip_prefix("package/icons/")?.split_once('/')?;
    let variant = match style {
        "outline" => "regular",
        "filled" => "fill",
        _ => return None,
    };
    let name = file.strip_suffix(".svg")?;
    is_name(name).then(|| format!("{variant}/{name}.svg"))
}

/// One flat folder. Unlike Bootstrap, keep every suffix as part of the name.
fn place_lucide(path: &str) -> Option<String> {
    let name = path.strip_prefix("package/icons/")?.strip_suffix(".svg")?;
    is_name(name).then(|| format!("regular/{name}.svg"))
}

/// An icon name as the libraries spell them; nothing else reaches a path.
fn is_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Largest icon file read, and all of a library's files together.
const MAX_SVG: u64 = 256 * 1024;
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;
const ALLOWED: &str = "downloads-allowed";

/// Library id → its download in this process.
static JOBS: Mutex<BTreeMap<&'static str, Download>> = Mutex::new(BTreeMap::new());
/// (library, variant) → its icon names, sorted; dropped when the library is installed again.
type Names = HashMap<(&'static str, String), Arc<[String]>>;
static NAMES: Mutex<Option<Names>> = Mutex::new(None);
/// Set by [`use_dir`].
static DIR: OnceLock<PathBuf> = OnceLock::new();

fn set(id: &'static str, state: Download) {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner).insert(id, state);
}

/// Keep the icons in `dir` instead of the user's folder, for this process (a Nightly's profile,
/// tests). The first call wins.
pub fn use_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// The icons folder: `FigCraft/Icons` in the platform's folder for app data (beside the suite's
/// font store). FigCraft's own folder: it is read and written outside any automation roots
/// ([`fa::app_owned`]), with names no command chooses.
pub fn dir() -> Option<PathBuf> {
    if let Some(dir) = DIR.get() {
        return Some(dir.clone());
    }
    // This crate's tests never touch the user's icons.
    if cfg!(test) {
        return Some(std::env::temp_dir().join(format!("figcraft-icons-tests-{}", std::process::id())));
    }
    let store = craft_font_catalog::font_store_dir(&craft_font_catalog::FontEnv::from_process())?;
    Some(store.with_file_name("FigCraft").join("Icons"))
}

pub fn library(id: &str) -> Option<&'static Library> {
    LIBRARIES.iter().find(|l| l.id == id)
}

/// Whether `lib`'s icons are on this computer.
pub fn installed(lib: &Library) -> bool {
    dir().is_some_and(|d| fa::app_owned(|| fa::is_dir(d.join(lib.id).join(lib.variants[0]))))
}

/// Whether the user allowed downloading icon libraries.
pub fn downloads_allowed() -> bool {
    dir().is_some_and(|d| fa::app_owned(|| fa::exists(d.join(ALLOWED))))
}

/// Allow downloading icon libraries. Only from the user's own action in the app's interface (a
/// Download button in the Icons tab), never from a command: agents can't.
pub fn allow_downloads() -> std::result::Result<(), String> {
    let dir = dir().ok_or("this system has no folder for app data")?;
    fa::app_owned(|| fa::create_dir_all(&dir).and_then(|()| fa::write(dir.join(ALLOWED), b""))).map_err(|e| e.to_string())
}

/// `lib`'s download in this process, if one ran.
pub fn download_state(lib: &Library) -> Option<Download> {
    JOBS.lock().unwrap_or_else(PoisonError::into_inner).get(lib.id).cloned()
}

/// The names of `lib`'s icons in `variant`, sorted (empty when it isn't installed).
pub fn names(lib: &'static Library, variant: &str) -> Arc<[String]> {
    let mut cache = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(found) = cache.get(&(lib.id, variant.to_string())) {
        return found.clone();
    }
    let mut list: Vec<String> = dir()
        .and_then(|d| fa::app_owned(|| fa::read_dir(d.join(lib.id).join(variant))).ok())
        .into_iter()
        .flatten()
        .filter_map(|p| p.file_name()?.to_str()?.strip_suffix(".svg").filter(|n| is_name(n)).map(str::to_string))
        .collect();
    list.sort();
    let list: Arc<[String]> = list.into();
    // An empty list isn't kept: the library may be installing.
    if !list.is_empty() {
        cache.insert((lib.id, variant.to_string()), list.clone());
    }
    list
}

/// The names in `names` holding every word of `query` (any case).
pub fn search<'a>(names: &'a [String], query: &str) -> Vec<&'a str> {
    let q = query.to_lowercase();
    let words: Vec<&str> = q.split(|c: char| c.is_whitespace() || c == '-').filter(|w| !w.is_empty()).collect();
    names.iter().filter(|n| words.iter().all(|w| n.contains(w))).map(String::as_str).collect()
}

/// Icon `name` of `lib` in `variant` as SVG drawn in `color`.
pub fn svg(lib: &Library, variant: &str, name: &str, color: Color) -> std::result::Result<String, String> {
    if !lib.variants.contains(&variant) {
        return Err(format!("{} has no variant `{variant}`; it has {}", lib.name, lib.variants.join(", ")));
    }
    if !is_name(name) {
        return Err(format!("`{name}` is not an icon name"));
    }
    if !installed(lib) {
        return Err(format!("{} isn't downloaded; download it in the Icons tab or with icons.download", lib.name));
    }
    let path = dir().ok_or("this system has no folder for app data")?.join(lib.id).join(variant).join(format!("{name}.svg"));
    let bytes = fa::app_owned(|| fa::read_capped(&path, MAX_SVG)).map_err(|_| format!("{} has no icon `{name}` in {variant}", lib.name))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{}'s icon `{name}` isn't text", lib.name))?;
    Ok(text.replace("currentColor", &color.to_css_hex()))
}

/// Icon `name` drawn in `color`, alone in a document of its own (the Icons tab's tiles).
pub fn preview(lib: &Library, variant: &str, name: &str, color: Color) -> Option<(figcraft_doc::Document, figcraft_doc::NodeId)> {
    let text = svg(lib, variant, name, color).ok()?;
    let mut doc = figcraft_doc::Document::new(name);
    let page = doc.current_page?;
    let id = figcraft_svg::import_svg(&mut doc, text.as_bytes(), page, 0.0, 0.0, name).ok()?;
    Some((doc, id))
}

/// Unpack `lib`'s archive `tgz` into `into/<lib id>`, replacing what was there: the number of icons.
fn unpack(lib: &Library, tgz: &[u8], into: &Path) -> std::result::Result<usize, String> {
    fa::app_owned(|| unpack_into(lib, tgz, into))
}

fn unpack_into(lib: &Library, tgz: &[u8], into: &Path) -> std::result::Result<usize, String> {
    let fail = |e: &dyn std::fmt::Display| format!("couldn't unpack {}: {e}", lib.name);
    let part = into.join(format!("{}.part", lib.id));
    let _ = fa::remove_dir_all(&part);
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    let (mut icons, mut total, mut licence) = (0, 0u64, false);
    for entry in archive.entries().map_err(|e| fail(&e))? {
        let mut entry = entry.map_err(|e| fail(&e))?;
        let path = entry.path().map_err(|e| fail(&e))?.to_string_lossy().into_owned();
        let to = if matches!(path.as_str(), "package/LICENSE" | "package/LICENSE.md") { Some("LICENSE".to_string()) } else { (lib.place)(&path) };
        let Some(to) = to.filter(|_| entry.size() <= MAX_SVG) else { continue };
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|e| fail(&e))?;
        if to == "LICENSE" {
            licence = !bytes.iter().all(u8::is_ascii_whitespace);
        } else if let Some(convert) = lib.to_svg {
            let svg = convert(&bytes).filter(|s| s.len() as u64 <= MAX_SVG).ok_or_else(|| fail(&format_args!("invalid icon in {path}")))?;
            bytes = svg.into_bytes();
        }
        total += entry.size().max(bytes.len() as u64);
        if total > MAX_UNPACKED {
            return Err(format!("{} unpacks to more than {} MB", lib.name, MAX_UNPACKED / 1024 / 1024));
        }
        let file = part.join(&to);
        file.parent().map_or(Ok(()), fa::create_dir_all).and_then(|()| fa::write(&file, &bytes)).map_err(|e| fail(&e))?;
        icons += usize::from(to != "LICENSE");
    }
    if icons == 0 || !licence {
        let _ = fa::remove_dir_all(&part);
        let missing = if icons == 0 { "icons" } else { "licence" };
        return Err(format!("{}'s archive has no {missing}", lib.name));
    }
    let dest = into.join(lib.id);
    if fa::exists(&dest) {
        fa::remove_dir_all(&dest).map_err(|e| fail(&e))?;
    }
    fa::rename(&part, &dest).map_err(|e| fail(&e))?;
    if let Some(cache) = NAMES.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
        cache.retain(|(id, _), _| *id != lib.id);
    }
    sketch::forget(lib.id);
    Ok(icons)
}

/// Download `lib`'s archive, reporting bytes read, and check it against its pinned size and sha256.
fn fetch(lib: &'static Library) -> std::result::Result<Vec<u8>, String> {
    let fail = |e: &dyn std::fmt::Display| format!("couldn't download {}: {e}", lib.name);
    let response = ureq::get(lib.url).call().map_err(|e| fail(&e))?;
    let mut reader = response.into_body().into_with_config().limit(lib.size + 1).reader();
    let mut bytes = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    loop {
        let n = reader.read(&mut chunk).map_err(|e| fail(&e))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        set(lib.id, Download::Running { done: bytes.len() as u64, total: lib.size });
    }
    let sum = format!("{:x}", Sha256::digest(&bytes));
    if bytes.len() as u64 != lib.size || sum != lib.sha256 {
        return Err(format!("{}'s download isn't the expected file (size or checksum differs); nothing was installed", lib.name));
    }
    Ok(bytes)
}

fn lib_param(cmd: &str, p: &Value) -> Result<&'static Library> {
    let id = req_string(cmd, p, "library")?;
    library(&id).ok_or_else(|| bad(cmd, format!("no icon library `{id}`; there are {}", LIBRARIES.map(|l| l.id).join(", "))))
}

fn state_json(lib: &Library) -> Value {
    let mut out = json!({"id": lib.id, "name": lib.name, "licence": lib.licence, "variants": lib.variants, "installed": installed(lib)});
    match download_state(lib) {
        Some(Download::Running { done, total }) => {
            out["state"] = json!("downloading");
            out["done"] = json!(done);
            out["total"] = json!(total);
        }
        Some(Download::Failed(error)) => {
            out["state"] = json!("failed");
            out["error"] = json!(error);
        }
        Some(Download::Installed) | None => {}
    }
    out
}

impl Library {
    pub fn display_name<'a>(&self, prefs: &'a crate::Prefs) -> &'a str {
        prefs.icon_libraries.get(self.id).map(|p| p.name.as_str()).filter(|name| !name.is_empty()).unwrap_or(self.name)
    }

    pub fn hidden(&self, prefs: &crate::Prefs) -> bool {
        prefs.icon_libraries.get(self.id).is_some_and(|p| p.hidden)
    }

    fn listing(&self, prefs: &crate::Prefs) -> Value {
        let mut item = state_json(self);
        item["displayName"] = json!(self.display_name(prefs));
        item["hidden"] = json!(self.hidden(prefs));
        item
    }
}

fn configure(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "icons.configure";
    let lib = lib_param(CMD, p)?;
    let mut next = s.prefs.icon_libraries.get(lib.id).cloned().unwrap_or_default();
    if let Some(value) = p.get("displayName") {
        let name = value.as_str().ok_or_else(|| bad(CMD, "displayName must be text"))?.trim();
        if name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err(bad(CMD, "use a single line of up to 48 characters"));
        }
        let key = name.to_lowercase();
        if LIBRARIES
            .iter()
            .any(|other| other.id != lib.id && (other.name.to_lowercase() == key || other.display_name(&s.prefs).to_lowercase() == key))
        {
            return Err(bad(CMD, "another icon library already uses this name"));
        }
        next.name = if name == lib.name { String::new() } else { name.to_owned() };
    }
    if let Some(value) = p.get("hidden") {
        next.hidden = value.as_bool().ok_or_else(|| bad(CMD, "hidden must be true or false"))?;
    }
    if next.name.is_empty() && !next.hidden {
        s.prefs.icon_libraries.remove(lib.id);
    } else {
        s.prefs.icon_libraries.insert(lib.id.to_owned(), next);
    }
    Ok(lib.listing(&s.prefs))
}

/// `icons.download`: download and unpack a library on a thread of its own.
fn download(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "icons.download";
    let lib = lib_param(CMD, p)?;
    if matches!(download_state(lib), Some(Download::Running { .. })) || installed(lib) {
        return Ok(state_json(lib));
    }
    if let Some(why) = fa::network_refused() {
        return Err(EngineError::Disabled(CMD.into(), why));
    }
    if !downloads_allowed() {
        return Err(EngineError::Disabled(
            CMD.into(),
            "downloading icon libraries is turned off; the user turns it on with Download in the Icons tab".into(),
        ));
    }
    let dir = dir().ok_or_else(|| EngineError::Other("this system has no folder for app data".into()))?;
    set(lib.id, Download::Running { done: 0, total: lib.size });
    let spawned = std::thread::Builder::new().name("figcraft-icon-download".into()).spawn(move || {
        let done = fetch(lib).and_then(|tgz| unpack(lib, &tgz, &dir));
        set(lib.id, done.map_or_else(Download::Failed, |_| Download::Installed));
    });
    if let Err(e) = spawned {
        set(lib.id, Download::Failed(e.to_string()));
        return Err(EngineError::Other(format!("couldn't start the download: {e}")));
    }
    Ok(state_json(lib))
}

/// `icons.search`: icon names matching a query, in the installed libraries.
fn search_cmd(_: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "icons.search";
    // Without a library, a variant only some libraries have searches just those.
    let libs: Vec<&'static Library> = match (p.get("library"), string(p, "variant")) {
        (Some(_), _) => vec![lib_param(CMD, p)?],
        (None, Some(v)) => LIBRARIES.iter().filter(|l| installed(l) && l.variants.contains(&v.as_str())).collect(),
        (None, None) => LIBRARIES.iter().filter(|l| installed(l)).collect(),
    };
    let query = string(p, "query").unwrap_or_default();
    let limit = num(p, "limit").map_or(200, |n| n.clamp(1.0, 2000.0) as usize);
    let mut icons = Vec::new();
    let mut total = 0;
    for lib in libs {
        let variant = string(p, "variant").unwrap_or_else(|| lib.variants[0].to_string());
        if !lib.variants.contains(&variant.as_str()) {
            return Err(bad(CMD, format!("{} has no variant `{variant}`; it has {}", lib.name, lib.variants.join(", "))));
        }
        let names = names(lib, &variant);
        let found = search(&names, &query);
        total += found.len();
        icons.extend(found.into_iter().take(limit.saturating_sub(icons.len())).map(|n| json!({"library": lib.id, "variant": variant, "name": n})));
    }
    Ok(json!({"icons": icons, "total": total}))
}

/// `icons.insert`: an icon as a frame of vector layers, centred on a point.
fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "icons.insert";
    let lib = lib_param(CMD, p)?;
    let variant = string(p, "variant").unwrap_or_else(|| lib.variants[0].to_string());
    let name = req_string(CMD, p, "name")?;
    let size = num(p, "size").unwrap_or(24.0);
    if !(1.0..=4096.0).contains(&size) {
        return Err(bad(CMD, "`size` is from 1 to 4096"));
    }
    let color = match string(p, "color") {
        Some(c) => Color::from_hex_or_name(&c).ok_or_else(|| bad(CMD, format!("`{c}` is not a colour")))?,
        None => Color::BLACK,
    };
    let text = svg(lib, &variant, &name, color).map_err(|e| bad(CMD, e))?;
    let page = s.page()?;
    let center = s.ds().map(|d| (d.view.cx, d.view.cy)).unwrap_or((0.0, 0.0));
    let (x, y) = (num(p, "x").unwrap_or(center.0), num(p, "y").unwrap_or(center.1));
    let doc = s.doc_mut()?;
    let id = figcraft_svg::import_svg(doc, text.as_bytes(), page, 0.0, 0.0, &name).map_err(|e| bad(CMD, e.to_string()))?;
    let side = doc.get(id).map(|n| n.width.max(n.height))?;
    if side > 0.0 {
        crate::cmd::arrange::scale_node(doc, id, size / side)?;
    }
    let n = doc.get_mut(id)?;
    n.transform = figcraft_geom::Affine::translate(((x - n.width / 2.0).round(), (y - n.height / 2.0).round()));
    s.set_selection(vec![id]);
    Ok(json!({"id": id}))
}

/// The icon library commands.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "icons.libraries",
            "Icon libraries",
            "{}  the icon libraries (Phosphor Icons, Bootstrap Icons, Hugeicons Free, Tabler Icons, Lucide), whether each is downloaded, and whether downloading them is turned on → {allowed, libraries: [{id, name, licence, variants, installed, state?: downloading|failed, done?, total?, error?}]}",
            false,
            |s, _| Ok(json!({"allowed": downloads_allowed(), "libraries": LIBRARIES.iter().map(|lib| lib.listing(&s.prefs)).collect::<Vec<_>>()}))
        ),
        spec!(
            "icons.download",
            "Download icon library",
            "{library}  downloads an icon library (a pinned, checksum-verified npm archive) on a thread of its own and saves its icons as SVGs in FigCraft's icons folder; refused while the user has downloading icons turned off (only the user turns it on, with Download in the Icons tab). Call again or call icons.libraries to see its progress → {id, name, installed, state?: downloading|failed, done?, total?, error?}",
            false,
            download
        ),
        spec!(
            "icons.search",
            "Search icons",
            "{query? (words the name holds; empty: all), library? (default: every downloaded one), variant? (default: the library's first), limit? (default 200, at most 2000)}  icons of the downloaded libraries by name → {icons: [{library, variant, name}], total}",
            false,
            search_cmd
        ),
        spec!(
            "icons.insert",
            "Insert icon",
            "{library, name, variant? (Phosphor: regular|thin|light|bold|fill|duotone; Bootstrap and Tabler: regular|fill; Hugeicons Free and Lucide: regular), size? (px, 1–4096, default 24), color? (hex or CSS name, default black), x?, y? (its centre; default: the middle of the view)}  places a downloaded icon as a frame of vector layers on the current page and selects it → {id}",
            true,
            insert
        ),
        spec!(
            "icons.configure",
            "Configure icon library",
            "{library, displayName? (empty resets), hidden?}  set local display preferences in the Icons tab without changing package files or command ids. icons.libraries also returns displayName and hidden.",
            false,
            configure
        ),
        sketch::spec(),
    ]
}

#[cfg(test)]
#[path = "icons_tests.rs"]
mod tests;
