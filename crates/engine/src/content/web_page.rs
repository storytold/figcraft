//! Web pages as editable designs: a page's HTML and CSS — fetched from an address, read from an
//! `.html` file or passed as source — become one frame of auto layout frames, text layers and
//! placeholders, the way the page lays out at the width asked for.
//!
//! This is a reading of the page's markup and styles, not a browser: scripts don't run (content a
//! script adds is missing, so a page built in the browser needs its server-rendered HTML), images
//! aren't downloaded, and layout is approximated with auto layout. What is left out comes back as
//! warnings.

mod build;
mod css;
mod html;
mod style;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use figcraft_doc::{Document, NodeKind};
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::params::{num, string};
use crate::{DocState, EngineError, Result, Session, bad, spec};

use self::css::Viewport;
use self::html::{Child, Element};
use self::style::Sheet;

/// The largest page source read (bytes).
pub const MAX_SOURCE: usize = 8 << 20;
/// The largest style sheet read (bytes).
const MAX_SHEET: usize = 4 << 20;
/// How many style sheets a page reads, linked and imported together.
const MAX_SHEETS: usize = 16;
/// How deep `@import`s nest.
const MAX_IMPORT_DEPTH: usize = 8;
/// The viewport a page is laid out for unless asked otherwise.
pub const DEFAULT_WIDTH: f64 = 1440.0;
pub const DEFAULT_HEIGHT: f64 = 900.0;

/// Where a page or a style sheet was read from: what the addresses in it are read against.
#[derive(Clone, Debug)]
pub enum Origin {
    /// Nowhere: the page came as source, and has no address to read other files from.
    None,
    /// The folder of the file (a relative path is relative to the working folder).
    Folder(PathBuf),
    /// The address it came from, after redirects.
    Web(String),
}

/// Options of a conversion.
pub struct Options<'a> {
    /// CSS applied after the page's own.
    pub css: Option<&'a str>,
    /// The document's name; default the page's title.
    pub name: Option<&'a str>,
    pub width: f64,
    pub height: f64,
}

impl Default for Options<'_> {
    fn default() -> Self {
        Self { css: None, name: None, width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT }
    }
}

/// Watching a conversion run elsewhere: it stops when `cancel` is set, and `progress` hears how
/// many style sheets were read.
#[derive(Default)]
pub struct Control<'a> {
    pub cancel: Option<&'a AtomicBool>,
    pub progress: Option<&'a dyn Fn(usize)>,
}

impl Control<'_> {
    fn cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

/// What stopped a style sheet from being read.
enum Unread {
    /// The page's budget of style sheets was spent.
    Omitted,
    Failed(String),
}

/// Reads a page's style sheets, linked and imported, each against where the sheet that names it
/// came from, within one budget.
struct Reader<'a, 'c> {
    vp: Viewport,
    control: &'a Control<'c>,
    read: usize,
    omitted: usize,
    unmatched: usize,
    warnings: Vec<String>,
    sheets: Vec<Sheet>,
}

impl Reader<'_, '_> {
    /// Style sheet `href` named by a sheet or page that came from `origin`: its text and its own
    /// origin.
    fn read(&mut self, origin: &Origin, href: &str) -> std::result::Result<(String, Origin), Unread> {
        if self.control.cancelled() {
            return Err(Unread::Failed("cancelled".into()));
        }
        if self.read >= MAX_SHEETS {
            self.omitted += 1;
            return Err(Unread::Omitted);
        }
        self.read += 1;
        let out = match origin {
            Origin::None => Err("a page given as source has no address to read it from: pass its CSS in `css`".into()),
            Origin::Folder(dir) => read_file_sheet(dir, href),
            Origin::Web(base) => match resolve_url(base, href) {
                Some(url) => fetch(&url, MAX_SHEET).map(|(text, at)| (text, Origin::Web(at))),
                None => Err("not a web address".into()),
            },
        };
        if let Some(progress) = self.control.progress {
            progress(self.read);
        }
        out.map_err(Unread::Failed)
    }

    /// Add style sheet `text` that came from `origin`, its `@import`s (read against `origin`)
    /// first, as CSS orders them; `depth`: how many imports deep it is.
    fn add(&mut self, text: &str, origin: &Origin, depth: usize) {
        let mut notes = css::SheetNotes::default();
        let rules = css::parse_sheet(text, self.vp, &mut notes);
        self.unmatched += notes.unmatched_rules;
        for url in notes.imports {
            if depth >= MAX_IMPORT_DEPTH {
                self.omitted += 1;
                continue;
            }
            self.link(origin, &url, depth + 1);
        }
        self.sheets.push(Sheet { origin: 1, rules });
    }

    /// Read and add the sheet `href` names, from a page or sheet that came from `origin`.
    fn link(&mut self, origin: &Origin, href: &str, depth: usize) {
        match self.read(origin, href) {
            Ok((text, at)) => self.add(&text, &at, depth),
            Err(Unread::Failed(why)) => self.warnings.push(format!("style sheet {href} wasn't read: {why}")),
            Err(Unread::Omitted) => {}
        }
    }
}

/// Style sheet `href` next to a page file in `dir` (or below it): only relative paths.
fn read_file_sheet(dir: &Path, href: &str) -> std::result::Result<(String, Origin), String> {
    let lower = href.to_ascii_lowercase();
    if lower.contains("://") || lower.starts_with("//") || lower.starts_with("data:") {
        return Err("only style sheets on this computer are read for a file".into());
    }
    let rel = href.split(['?', '#']).next().unwrap_or(href);
    let path = dir.join(rel.trim_start_matches('/'));
    let text = crate::cmd::file::read_capped(&path.to_string_lossy(), MAX_SHEET as u64)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .map_err(|e| e.to_string())?;
    let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok((text, Origin::Folder(folder)))
}

/// The folder a page file at `path` reads its style sheets from (`""`, the working folder, for a
/// bare file name).
pub fn folder_of(path: &str) -> PathBuf {
    Path::new(path).parent().map(Path::to_path_buf).unwrap_or_default()
}

/// A document of page `source`, which came from `origin`, with warnings for what was left out.
pub fn from_source(source: &str, origin: Origin, opts: &Options<'_>) -> Result<(Document, Vec<String>)> {
    from_source_with(source, origin, opts, &Control::default())
}

/// [`from_source`] watched by `control`.
pub fn from_source_with(source: &str, origin: Origin, opts: &Options<'_>, control: &Control<'_>) -> Result<(Document, Vec<String>)> {
    if source.len() > MAX_SOURCE {
        return Err(EngineError::Other(format!("the page is larger than {} MB", MAX_SOURCE >> 20)));
    }
    let vp = Viewport { width: opts.width, height: opts.height };
    let parsed = html::parse(source);
    let mut warnings = Vec::new();
    if parsed.truncated {
        warnings.push(format!("the page has more than {} elements: the rest was left out", html::MAX_ELEMENTS));
    }
    let root = parsed.root;

    // The style sheets, in the order the page has them.
    enum Entry {
        Inline(String),
        Link(String),
    }
    let mut entries = Vec::new();
    let mut scripts = false;
    root.walk(&mut |e| match e.tag.as_str() {
        "style" if e.attr("media").is_none_or(|m| css::media_matches(m, vp)) => entries.push(Entry::Inline(e.text())),
        "link" if is_stylesheet(e) && e.attr("media").is_none_or(|m| css::media_matches(m, vp)) => {
            if let Some(href) = e.attr("href") {
                entries.push(Entry::Link(href.to_string()));
            }
        }
        "script" => scripts = true,
        _ => {}
    });
    let mut defaults = css::SheetNotes::default();
    let mut reader = Reader {
        vp,
        control,
        read: 0,
        omitted: 0,
        unmatched: 0,
        warnings: Vec::new(),
        sheets: vec![Sheet { origin: 0, rules: css::parse_sheet(style::DEFAULT_SHEET, vp, &mut defaults) }],
    };
    for entry in entries {
        match entry {
            Entry::Inline(text) => reader.add(&text, &origin, 0),
            Entry::Link(href) => reader.link(&origin, &href, 0),
        }
    }
    if let Some(extra) = opts.css {
        reader.add(extra, &origin, 0);
    }
    if control.cancelled() {
        return Err(EngineError::Other("cancelled".into()));
    }
    warnings.append(&mut reader.warnings);
    if reader.omitted > 0 {
        warnings.push(format!(
            "{} style sheet{} weren't read: a page reads at most {MAX_SHEETS}, linked and imported together, with imports at most {MAX_IMPORT_DEPTH} deep",
            reader.omitted,
            if reader.omitted == 1 { "" } else { "s" }
        ));
    }
    if reader.unmatched > 0 {
        warnings.push(format!(
            "{} CSS rule{} for states and relations a still page doesn't have (like :hover, sibling and position selectors, ::before) were left out",
            reader.unmatched,
            if reader.unmatched == 1 { "" } else { "s" }
        ));
    }
    if scripts {
        warnings.push("scripts don't run: content a script would add or change is missing".into());
    }
    let sheets = reader.sheets;

    let (html_el, body_el) = page_parts(&root);
    let title = root.find("title").map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
    let name = opts.name.map(str::to_string).or(title).unwrap_or_else(|| "Web page".into());
    figcraft_text::fontdb::scan_system_fonts();
    let base = match &origin {
        Origin::Web(url) => Some(url.as_str()),
        _ => None,
    };
    let mut builder = build::Builder::new(&sheets, vp, base);
    let plan = builder.page(&html_el, &body_el, &name);
    warnings.extend(builder.notes.messages());
    let (doc, more) = make(plan, &name)?;
    warnings.extend(more);
    Ok((doc, warnings))
}

fn is_stylesheet(e: &Element) -> bool {
    e.attr("rel").is_some_and(|r| r.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("stylesheet")))
        && !e.attr("rel").is_some_and(|r| r.to_ascii_lowercase().contains("alternate"))
}

/// The page's `html` and `body` elements, made up where the source leaves them out.
fn page_parts(root: &Element) -> (Element, Element) {
    let html = root.find("html").cloned().unwrap_or_else(|| Element { tag: "html".into(), children: root.children.clone(), ..Element::default() });
    let body = html.find("body").cloned().unwrap_or_else(|| Element {
        tag: "body".into(),
        children: html.children.iter().filter(|c| !matches!(c, Child::Element(e) if e.tag == "head")).cloned().collect(),
        ..Element::default()
    });
    let mut html_only = html;
    html_only.children.clear();
    (html_only, body)
}

/// Make the planned layers in a document of their own named `name`.
fn make(plan: build::Plan, name: &str) -> Result<(Document, Vec<String>)> {
    let mut s = Session::with_document(Document::new(name));
    let made = s.execute("node.create", &plan.create_params())?;
    let mut warnings = Vec::new();
    let mut svgs = SvgNotes::default();
    finish(&mut s, &plan, &made, &mut svgs)?;
    if svgs.failed > 0 {
        let n = svgs.failed;
        warnings.push(format!("{n} inline SVG{} couldn't be read and stay empty frames", if n == 1 { "" } else { "s" }));
    }
    let more = svgs.notes.len().saturating_sub(MAX_SVG_NOTES);
    warnings.extend(svgs.notes.into_iter().take(MAX_SVG_NOTES).map(|n| format!("inline SVG: {n}")));
    if more > 0 {
        warnings.push(format!("inline SVG: {more} more note{}", if more == 1 { "" } else { "s" }));
    }
    let ds = s.docs.pop().ok_or(EngineError::NoDocument)?;
    let mut doc = std::sync::Arc::try_unwrap(ds.doc).unwrap_or_else(|d| (*d).clone());
    doc.current_page = doc.first_page();
    doc.take_dirty();
    Ok((doc, warnings))
}

/// How many of the inline SVGs' notes are listed one by one.
const MAX_SVG_NOTES: usize = 20;

/// What importing a page's inline SVGs left out.
#[derive(Default)]
struct SvgNotes {
    /// SVGs that couldn't be read at all.
    failed: usize,
    /// The importer's notes on what it left out or approximated, each once.
    notes: Vec<String>,
}

/// Style the text ranges and import the SVGs of `plan`, made as `made` (`node.create`'s result).
fn finish(s: &mut Session, plan: &build::Plan, made: &Value, svgs: &mut SvgNotes) -> Result<()> {
    let id = made.get("id").and_then(crate::params::id_of).ok_or_else(|| EngineError::Other("a layer of the page wasn't made".into()))?;
    for run in &plan.runs {
        s.execute("node.set", &json!({"ids": [id.0], "props": run}))?;
    }
    if let Some(svg) = &plan.svg {
        let (w, h) = s.doc().ok().and_then(|d| d.node(id)).map_or((0.0, 0.0), |n| (n.width, n.height));
        let doc = s.doc_mut()?;
        match figcraft_svg::import_svg_with_notes(doc, svg.as_bytes(), id, 0.0, 0.0, "svg") {
            Ok(imported) => {
                // Drawn at the size the page gives it.
                let (iw, ih) = doc.node(imported.frame).map_or((0.0, 0.0), |n| (n.width, n.height));
                if iw > 0.0 && ih > 0.0 && w > 0.0 && h > 0.0 && (iw - w).abs() + (ih - h).abs() > 0.01 {
                    crate::cmd::arrange::scale_node(doc, imported.frame, (w / iw).min(h / ih))?;
                }
                for note in imported.notes {
                    if !svgs.notes.contains(&note) {
                        svgs.notes.push(note);
                    }
                }
            }
            Err(_) => svgs.failed += 1,
        }
    }
    let kids = made.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    for (child, made) in plan.children.iter().zip(kids) {
        finish(s, child, made, svgs)?;
    }
    Ok(())
}

/// `href` read against page address `base` (`https://` or `http://`).
/// Resolved as browsers resolve it (the WHATWG URL standard); `None` unless both are web addresses
/// (`data:`, `mailto:` and `javascript:` aren't read).
pub(crate) fn resolve_url(base: &str, href: &str) -> Option<String> {
    let base = url::Url::parse(base.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    let out = base.join(href.trim()).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
    Some(out.to_string())
}

/// An address `file.openWebPage` takes: `http(s)://…`, or a bare host (`example.com/page`), read
/// as https.
fn web_address(cmd: &str, url: &str) -> Result<String> {
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(url.to_string());
    }
    if lower.contains("://") || url.is_empty() || url.contains(char::is_whitespace) {
        return Err(bad(cmd, "`url` must be an http:// or https:// address"));
    }
    Ok(format!("https://{url}"))
}

/// The text at `url` (at most `max` bytes) and the address it came from after redirects.
#[cfg(not(target_arch = "wasm32"))]
fn fetch(url: &str, max: usize) -> std::result::Result<(String, String), String> {
    use std::io::Read as _;
    use ureq::ResponseExt as _;
    if let Some(why) = crate::file_access::network_refused() {
        return Err(why);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(20))).build().into();
    let response = agent.get(url).header("Accept", "text/html,text/css,*/*;q=0.5").call().map_err(|e| e.to_string())?;
    let at = response.get_uri().to_string();
    let mut reader = response.into_body().into_with_config().limit(max as u64 + 1).reader();
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > max {
        return Err(format!("larger than {} MB", max >> 20));
    }
    Ok((String::from_utf8_lossy(&bytes).into_owned(), at))
}

#[cfg(target_arch = "wasm32")]
fn fetch(_url: &str, _max: usize) -> std::result::Result<(String, String), String> {
    Err("the browser version can't fetch web pages: pass the page's source in `html`".into())
}

/// The page a `file.openWebPage` call asks for.
enum Source {
    Url(String),
    Html(String),
}

/// The document of `source` laid out with `opts`, watched by `control`.
fn convert(source: &Source, opts: &Options<'_>, control: &Control<'_>) -> Result<(Document, Vec<String>)> {
    match source {
        Source::Url(url) => {
            let (text, at) = fetch(url, MAX_SOURCE).map_err(|e| EngineError::Other(format!("{url}: {e}")))?;
            if control.cancelled() {
                return Err(EngineError::Other("cancelled".into()));
            }
            from_source_with(&text, Origin::Web(at), opts, control)
        }
        Source::Html(text) => from_source_with(text, Origin::None, opts, control),
    }
}

/// Open `doc` as a new document of session `s`.
fn install(s: &mut Session, mut doc: Document, warnings: Vec<String>) -> Value {
    let background = s.new_page_background();
    for page in doc.pages.clone() {
        if let Some(NodeKind::Page { background: b, .. }) = doc.node_mut(page).map(|n| &mut n.kind) {
            *b = background;
        }
    }
    let summary = crate::cmd::file::import_summary(&doc);
    s.docs.push(DocState::new(doc, None));
    s.active = s.docs.len() - 1;
    if !warnings.is_empty() {
        s.message = Some(match warnings.as_slice() {
            [one] => one.clone(),
            more => format!("{} import warnings; first: {}", more.len(), more[0]),
        });
    }
    json!({"index": s.active, "summary": summary, "warnings": warnings})
}

/// Pages being opened in the background (`background: true`), by job number. The browser version
/// starts none.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
mod jobs {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard};

    use figcraft_doc::Document;

    /// How many pages open in the background at once.
    pub const MAX_JOBS: usize = 4;

    pub enum Stage {
        /// Fetching the page.
        Fetching,
        /// Reading its style sheets and making its layers.
        Converting,
        Done(Box<(Document, Vec<String>)>),
        Failed(String),
    }

    pub struct State {
        pub stage: Stage,
        /// How many style sheets were read so far.
        pub sheets: usize,
    }

    pub struct Job {
        pub cancel: Arc<AtomicBool>,
        pub state: Arc<Mutex<State>>,
    }

    static JOBS: Mutex<BTreeMap<u64, Job>> = Mutex::new(BTreeMap::new());
    static NEXT: AtomicU64 = AtomicU64::new(1);

    pub fn all() -> MutexGuard<'static, BTreeMap<u64, Job>> {
        JOBS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn next_id() -> u64 {
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    pub fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
        state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Start opening `source` on a thread of its own → `{job, state}`.
#[cfg(not(target_arch = "wasm32"))]
fn start_job(cmd: &str, source: Source, css: Option<String>, name: Option<String>, width: f64, height: f64) -> Result<Value> {
    use std::sync::{Arc, Mutex};
    let mut all = jobs::all();
    if all.len() >= jobs::MAX_JOBS {
        return Err(bad(cmd, format!("{} pages are already opening: wait for one, or cancel it", jobs::MAX_JOBS)));
    }
    let stage = if matches!(source, Source::Url(_)) { jobs::Stage::Fetching } else { jobs::Stage::Converting };
    let state = Arc::new(Mutex::new(jobs::State { stage, sheets: 0 }));
    let cancel = Arc::new(AtomicBool::new(false));
    let (st, stop) = (Arc::clone(&state), Arc::clone(&cancel));
    let work = move || {
        let progress = |n: usize| {
            let mut s = jobs::lock(&st);
            s.stage = jobs::Stage::Converting;
            s.sheets = n;
        };
        let control = Control { cancel: Some(&stop), progress: Some(&progress) };
        let opts = Options { css: css.as_deref(), name: name.as_deref(), width, height };
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| convert(&source, &opts, &control)));
        let stage = match out {
            Ok(Ok(done)) => jobs::Stage::Done(Box::new(done)),
            Ok(Err(e)) => jobs::Stage::Failed(e.to_string()),
            Err(_) => jobs::Stage::Failed("the page couldn't be converted".into()),
        };
        jobs::lock(&st).stage = stage;
    };
    std::thread::Builder::new()
        .name("figcraft-web-page".into())
        .stack_size(16 << 20)
        .spawn(work)
        .map_err(|e| EngineError::Other(format!("couldn't start opening the page: {e}")))?;
    let id = jobs::next_id();
    all.insert(id, jobs::Job { cancel, state });
    Ok(
        json!({"job": id, "state": if matches!(jobs::lock(&all[&id].state).stage, jobs::Stage::Fetching) { "fetching" } else { "converting" }, "sheets": 0}),
    )
}

#[cfg(target_arch = "wasm32")]
fn start_job(cmd: &str, _source: Source, _css: Option<String>, _name: Option<String>, _width: f64, _height: f64) -> Result<Value> {
    Err(bad(cmd, "the browser version opens pages in the foreground: leave out `background`"))
}

/// Job `id`'s state, opening its page in `s` when it is done; cancelling it with `cancel`.
fn poll_job(s: &mut Session, cmd: &str, id: u64, cancel: bool) -> Result<Value> {
    let mut all = jobs::all();
    let Some(job) = all.get(&id) else {
        return Err(bad(cmd, format!("no page is opening as job {id}")));
    };
    if cancel {
        job.cancel.store(true, Ordering::Relaxed);
        all.remove(&id);
        return Ok(json!({"job": id, "state": "cancelled"}));
    }
    let state = Arc::clone(&job.state);
    let mut st = jobs::lock(&state);
    let sheets = st.sheets;
    match std::mem::replace(&mut st.stage, jobs::Stage::Converting) {
        jobs::Stage::Done(done) => {
            drop(st);
            all.remove(&id);
            drop(all);
            let (doc, warnings) = *done;
            let mut out = install(s, doc, warnings);
            out["job"] = json!(id);
            out["state"] = json!("done");
            Ok(out)
        }
        jobs::Stage::Failed(why) => {
            drop(st);
            all.remove(&id);
            Err(EngineError::Other(why))
        }
        stage => {
            let name = if matches!(stage, jobs::Stage::Fetching) { "fetching" } else { "converting" };
            st.stage = stage;
            Ok(json!({"job": id, "state": name, "sheets": sheets}))
        }
    }
}

fn open_web_page(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.openWebPage";
    if let Some(job) = p.get("job") {
        let id = job.as_u64().ok_or_else(|| bad(cmd, "`job` must be the number a background open answered"))?;
        let cancel = p.get("cancel").and_then(Value::as_bool).unwrap_or(false);
        return poll_job(s, cmd, id, cancel);
    }
    if p.get("cancel").is_some() {
        return Err(bad(cmd, "`cancel` needs the `job` to cancel"));
    }
    let size = |k: &str, default: f64| -> Result<f64> {
        match num(p, k) {
            None => Ok(default),
            Some(v) if v.is_finite() && (100.0..=10_000.0).contains(&v) => Ok(v),
            Some(_) => Err(bad(cmd, format!("`{k}` must be between 100 and 10000"))),
        }
    };
    let (width, height) = (size("width", DEFAULT_WIDTH)?, size("height", DEFAULT_HEIGHT)?);
    let css = string(p, "css");
    let name = string(p, "name").map(|n| n.trim().chars().take(200).collect::<String>()).filter(|n| !n.is_empty());
    let source = match (string(p, "url"), string(p, "html")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "pass `url` or `html`, not both")),
        (Some(url), None) => {
            let url = web_address(cmd, &url)?;
            if let Some(why) = crate::file_access::network_refused() {
                return Err(EngineError::Disabled(cmd.into(), why));
            }
            Source::Url(url)
        }
        (None, Some(html)) => {
            if html.len() > MAX_SOURCE {
                return Err(bad(cmd, format!("the page is larger than {} MB", MAX_SOURCE >> 20)));
            }
            Source::Html(html)
        }
        (None, None) => return Err(bad(cmd, "pass `url` (a web address) or `html` (the page's source)")),
    };
    if p.get("background").and_then(Value::as_bool).unwrap_or(false) {
        return start_job(cmd, source, css, name, width, height);
    }
    let opts = Options { css: css.as_deref(), name: name.as_deref(), width, height };
    let (doc, warnings) = convert(&source, &opts, &Control::default())?;
    Ok(install(s, doc, warnings))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "file.openWebPage",
        "Open web page",
        "{url | html (the page's HTML source, its CSS in <style> elements and `css`), css? (more CSS, applied after the page's own), name? (the document's name; default the page's title), width? (the viewport width the page is laid out at, 100-10000, default 1440), height? (the viewport height for vh units and media queries, default 900), background? (true: open it on a thread of its own and answer {job, state} at once)} | {job (a background open's number: answers {job, state (fetching|converting), sheets (style sheets read)} until the page is done, then opens it), cancel? (true: stop it)}  opens a new unsaved document with the page as one frame: blocks become auto layout frames (flex containers keep their direction, alignment and gaps; grids their column count), text keeps its fonts, sizes, colours, weights and links, backgrounds, borders, corner radii and shadows carry over, and inline SVG becomes vectors. A `url` page's linked style sheets and their `@import`s are read too (at most 16 together). Scripts don't run and images aren't downloaded (they become grey placeholders) → {index, summary {name, pages, layers, images}, warnings (what was left out)}",
        false,
        open_web_page
    )]
}
