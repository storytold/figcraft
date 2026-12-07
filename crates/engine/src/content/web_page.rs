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
/// The largest linked style sheet read (bytes), and how many are read.
const MAX_SHEET: usize = 4 << 20;
const MAX_SHEETS: usize = 16;
/// The viewport a page is laid out for unless asked otherwise.
pub const DEFAULT_WIDTH: f64 = 1440.0;
pub const DEFAULT_HEIGHT: f64 = 900.0;

/// Where a page's linked style sheets are read from.
pub enum Links<'a> {
    /// Nowhere: the page came as source.
    None,
    /// The folder of the `.html` file.
    Folder(&'a std::path::Path),
    /// The web, relative to the page's address.
    Web(&'a str),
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

/// A document of page `source`, with warnings for what was left out.
pub fn from_source(source: &str, links: Links<'_>, opts: &Options<'_>) -> Result<(Document, Vec<String>)> {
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
    let mut notes = css::SheetNotes::default();
    let mut sheets = vec![Sheet { origin: 0, rules: css::parse_sheet(style::DEFAULT_SHEET, vp, &mut notes) }];
    let mut page_notes = css::SheetNotes::default();
    let mut linked = 0usize;
    let mut sources: Vec<String> = Vec::new();
    let mut unread_links = 0usize;
    let mut scripts = false;
    root.walk(&mut |e| match e.tag.as_str() {
        "style" if e.attr("media").is_none_or(|m| css::media_matches(m, vp)) => sources.push(e.text()),
        "link" if is_stylesheet(e) && e.attr("media").is_none_or(|m| css::media_matches(m, vp)) => {
            if let Some(href) = e.attr("href") {
                if linked >= MAX_SHEETS {
                    unread_links += 1;
                    return;
                }
                linked += 1;
                match read_linked(&links, href) {
                    Ok(text) => sources.push(text),
                    Err(why) => warnings.push(format!("style sheet {href} wasn't read: {why}")),
                }
            }
        }
        "script" => scripts = true,
        _ => {}
    });
    if unread_links > 0 {
        warnings.push(format!("only the first {MAX_SHEETS} linked style sheets were read"));
    }
    if let Some(extra) = opts.css {
        sources.push(extra.to_string());
    }
    let mut imports = 0usize;
    for src in &sources {
        let rules = css::parse_sheet(src, vp, &mut page_notes);
        // `@import`ed sheets go before the rules of the sheet that imports them.
        for url in std::mem::take(&mut page_notes.imports) {
            if imports >= MAX_SHEETS {
                continue;
            }
            imports += 1;
            match read_linked(&links, &url) {
                Ok(text) => {
                    let mut inner = css::SheetNotes::default();
                    let rules = css::parse_sheet(&text, vp, &mut inner);
                    page_notes.unmatched_rules += inner.unmatched_rules;
                    sheets.push(Sheet { origin: 1, rules });
                }
                Err(why) => warnings.push(format!("style sheet {url} wasn't read: {why}")),
            }
        }
        sheets.push(Sheet { origin: 1, rules });
    }
    if page_notes.unmatched_rules > 0 {
        warnings.push(format!(
            "{} CSS rule{} for states and relations a still page doesn't have (like :hover, sibling and position selectors, ::before) were left out",
            page_notes.unmatched_rules,
            if page_notes.unmatched_rules == 1 { "" } else { "s" }
        ));
    }
    if scripts {
        warnings.push("scripts don't run: content a script would add or change is missing".into());
    }

    let (html_el, body_el) = page_parts(&root);
    let title = root.find("title").map(|t| t.text().split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
    let name = opts.name.map(str::to_string).or(title).unwrap_or_else(|| "Web page".into());
    figcraft_text::fontdb::scan_system_fonts();
    let base = match links {
        Links::Web(url) => Some(url),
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
    let mut svg_failed = 0usize;
    finish(&mut s, &plan, &made, &mut svg_failed)?;
    if svg_failed > 0 {
        warnings.push(format!("{svg_failed} inline SVG{} couldn't be read and stay empty frames", if svg_failed == 1 { "" } else { "s" }));
    }
    let ds = s.docs.pop().ok_or(EngineError::NoDocument)?;
    let mut doc = std::sync::Arc::try_unwrap(ds.doc).unwrap_or_else(|d| (*d).clone());
    doc.current_page = doc.first_page();
    doc.take_dirty();
    Ok((doc, warnings))
}

/// Style the text ranges and import the SVGs of `plan`, made as `made` (`node.create`'s result).
fn finish(s: &mut Session, plan: &build::Plan, made: &Value, svg_failed: &mut usize) -> Result<()> {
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
            }
            Err(_) => *svg_failed += 1,
        }
    }
    let kids = made.get("children").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    for (child, made) in plan.children.iter().zip(kids) {
        finish(s, child, made, svg_failed)?;
    }
    Ok(())
}

/// Read a linked style sheet `href` of a page from `links`.
fn read_linked(links: &Links<'_>, href: &str) -> std::result::Result<String, String> {
    match links {
        Links::None => Err("a page given as source has no address to read it from: pass its CSS in `css`".into()),
        Links::Folder(dir) => {
            let lower = href.to_ascii_lowercase();
            if lower.contains("://") || lower.starts_with("//") || lower.starts_with("data:") {
                return Err("only style sheets next to the file are read".into());
            }
            let rel = href.split(['?', '#']).next().unwrap_or(href);
            let path = dir.join(rel.trim_start_matches('/'));
            crate::cmd::file::read_capped(&path.to_string_lossy(), MAX_SHEET as u64)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .map_err(|e| e.to_string())
        }
        Links::Web(base) => {
            let url = resolve_url(base, href).ok_or("not a web address")?;
            fetch(&url, MAX_SHEET).map(|(text, _)| text)
        }
    }
}

/// `href` read against page address `base` (`https://` or `http://`).
pub(crate) fn resolve_url(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(href.to_string());
    }
    if lower.contains(':')
        && !lower.starts_with('/')
        && lower.split(':').next().is_some_and(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+'))
    {
        // Another scheme (data:, mailto:, javascript:).
        return None;
    }
    let (scheme, rest) = base.split_once("://")?;
    if let Some(net) = href.strip_prefix("//") {
        return Some(format!("{scheme}://{net}"));
    }
    let host_end = rest.find('/').unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..host_end]);
    let path = rest[host_end..].split(['?', '#']).next().unwrap_or("");
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    if href.starts_with('?') {
        return Some(format!("{origin}{path}{href}"));
    }
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    Some(format!("{origin}{dir}{href}"))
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

fn open_web_page(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.openWebPage";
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
    let opts = Options { css: css.as_deref(), name: name.as_deref(), width, height };
    let (mut doc, warnings) = match (string(p, "url"), string(p, "html")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "pass `url` or `html`, not both")),
        (Some(url), None) => {
            let url = web_address(cmd, &url)?;
            if let Some(why) = crate::file_access::network_refused() {
                return Err(EngineError::Disabled(cmd.into(), why));
            }
            let (source, at) = fetch(&url, MAX_SOURCE).map_err(|e| EngineError::Other(format!("{url}: {e}")))?;
            from_source(&source, Links::Web(&at), &opts)?
        }
        (None, Some(source)) => from_source(&source, Links::None, &opts)?,
        (None, None) => return Err(bad(cmd, "pass `url` (a web address) or `html` (the page's source)")),
    };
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
    Ok(json!({"index": s.active, "summary": summary, "warnings": warnings}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "file.openWebPage",
        "Open web page",
        "{url | html (the page's HTML source, its CSS in <style> elements and `css`), css? (more CSS, applied after the page's own), name? (the document's name; default the page's title), width? (the viewport width the page is laid out at, 100-10000, default 1440), height? (the viewport height for vh units and media queries, default 900)}  opens a new unsaved document with the page as one frame: blocks become auto layout frames (flex containers keep their direction, alignment and gaps; grids their column count), text keeps its fonts, sizes, colours, weights and links, backgrounds, borders, corner radii and shadows carry over, and inline SVG becomes vectors. A `url` page's linked style sheets are read too. Scripts don't run and images aren't downloaded (they become grey placeholders) → {index, summary {name, pages, layers, images}, warnings (what was left out)}",
        false,
        open_web_page
    )]
}
