//! A prototype as one self-contained HTML file (#2886): every visible top-level frame of a page as
//! an embedded image, its click interactions as links. It opens from a local or network folder in
//! any browser, offline. Screens switch through the URL fragment (`:target`), so the browser's
//! own back and forward buttons and the "Back" action walk the screens shown.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_doc::proto::{Action, Overflow, Transition, Trigger};
use figcraft_geom::Rect;

use super::export::export_bytes_with;
use super::*;
use crate::dev::codegen::html::attr_escape;

/// Longest image side: big desktop frames export below 2x rather than as huge files.
const MAX_SIDE: f64 = 8192.0;

/// Screen links mark the history entry they make, so Back never leaves the prototype for the page
/// it was opened from (that entry, and a `#s…` URL followed from elsewhere, carry no mark).
///
/// Each time a screen shows, its After delay links start their timers (`arm`), counted from then.
/// Following a link cancels them at once (`stop`), and a timer only acts while its own screen
/// still shows and no screen change came in between (`g`), so a timer due in the same moment
/// can't follow a link of the screen that just went away. Long delays wait in steps the browser's
/// timer can hold. A new tab the browser blocks without a click shows the link instead, for the
/// viewer to click. A history entry the script didn't arm itself (`on` holds the one it did, none
/// after a cancel) arms its screen when it shows, also when it shows the same screen as the last,
/// as the start screen's entries with and without a fragment do. Leaving the page (a link in the
/// same tab) cancels the timers; when the browser brings the page back from its cache, the screen's
/// delays count again from then.
const NAV_SCRIPT: &str = "let t=[],g=0,on;\
const cur=()=>{const s=location.hash&&document.getElementById(location.hash.slice(1));return s&&s.classList.contains('s')?s:document.querySelector('.start')};\
const stop=()=>{t.forEach(clearTimeout);t=[];g++;on=null};\
const fire=a=>{if(!a.target)return a.click();const w=open(a.href,'_blank');if(w)w.opener=null;else{a.hidden=false;a.className='late'}};\
const arm=()=>{stop();document.querySelectorAll('.late').forEach(a=>{a.hidden=true;a.className=''});on=location.hash;const s=cur(),k=g;\
s.querySelectorAll('a[data-after]').forEach(a=>{const at=performance.now()+ +a.dataset.after;\
const w=()=>{if(k!==g||cur()!==s)return;const r=at-performance.now();if(r>0)t.push(setTimeout(w,Math.min(r,2e9)));else fire(a)};\
t.push(setTimeout(w,Math.min(+a.dataset.after,2e9)))})};\
document.addEventListener('click',e=>{const a=e.target.closest('a');if(!a||a.target)return;\
if(a.matches('[href^=\"#s\"]')){e.preventDefault();if(a.hash!==location.hash){location.hash=a.hash;history.replaceState(1,'');arm()}}\
else if(a.href.startsWith('javascript:')&&history.state)stop()});\
addEventListener('hashchange',()=>{if(location.hash!==on)arm()});\
addEventListener('pagehide',stop);addEventListener('pageshow',e=>{if(e.persisted)arm()});arm()";

/// What one hotspot does in the exported page.
enum Link {
    Screen(usize),
    Back,
    Url { url: String, new_tab: bool },
}

/// The HTML for every visible top-level frame of `page`, starting at its first flow (else its first
/// frame), and what the export left out. Errors when the page has no visible frames.
fn prototype_html(doc: &Document, page: NodeId) -> Result<(String, usize, Vec<String>)> {
    let cmd = "file.exportPrototypeHtml";
    let mut doc = doc.in_srgb().into_owned();
    // Instances play their main component's interactions, as in the player.
    crate::proto_run::play_interactions(&mut doc);
    // Zero-size frames have no image, so they are not screens: nothing may start on or link to them.
    let frames: Vec<(NodeId, Rect)> = doc
        .top_frames(page)
        .into_iter()
        .filter(|f| std::iter::once(*f).chain(doc.ancestors(*f)).all(|a| doc.node(a).is_some_and(|n| n.visible)))
        .filter_map(|f| doc.world_bounds(f).filter(|b| b.width() > 0.0 && b.height() > 0.0).map(|b| (f, b)))
        .collect();
    if frames.is_empty() {
        return Err(EngineError::Disabled(cmd.into(), "the page has no visible frames with a size".into()));
    }
    let index: HashMap<NodeId, usize> = frames.iter().enumerate().map(|(i, (f, _))| (*f, i)).collect();
    let (background, flows) = match &doc.get(page)?.kind {
        NodeKind::Page { prototype, flows, .. } => (prototype.background, flows.clone()),
        _ => return Err(bad(cmd, "`page` is not a page")),
    };
    let start = flows.iter().find_map(|f| doc.top_level_frame(f.start).and_then(|t| index.get(&t).copied())).unwrap_or(0);
    let mut left_out = BTreeSet::new();
    let mut screens = Vec::with_capacity(frames.len());
    for (i, &(frame, area)) in frames.iter().enumerate() {
        if doc.subtree(frame).iter().any(|n| doc.node(*n).is_some_and(|n| n.overflow != Overflow::None)) {
            left_out.insert("scrolling (screens show at their own size)".into());
        }
        let setting = ExportSetting { format: ExportFormat::Png, include_bounding_box: true, ..Default::default() };
        let png = export_bytes_with(&doc, &[frame], &setting, (MAX_SIDE / area.width().max(area.height())).min(2.0))?;
        let name = attr_escape(&doc.get(frame)?.name);
        let (w, h) = (area.width(), area.height());
        let mut s = format!(
            "<section id=\"s{i}\" class=\"s{}\" aria-label=\"{name}\" style=\"width:min({w:.2}px,100vw,calc(100vh*{w:.2}/{h:.2}));aspect-ratio:{w:.2}/{h:.2}\"><img alt=\"{name}\" src=\"data:image/png;base64,{}\">",
            if i == start { " start" } else { "" },
            base64::engine::general_purpose::STANDARD.encode(png)
        );
        for (node, r) in crate::proto_run::hotspots(&doc, frame) {
            let Some(link) = link_of(&doc, node, &index, &mut left_out) else { continue };
            let pct = |v: f64, of: f64| v / of * 100.0;
            let _ = write!(
                s,
                "<a {} aria-label=\"{}\" style=\"left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%\"></a>",
                link_attrs(&link),
                attr_escape(&doc.get(node)?.name),
                pct(r.x0 - area.x0, w),
                pct(r.y0 - area.y0, h),
                pct(r.width(), w),
                pct(r.height(), h)
            );
        }
        // After delay: a hidden link the script follows once the screen has shown for its delay. A
        // web link carries its address, shown when the browser blocks the tab the delay opens.
        for (ms, link) in delayed_links(&doc, frame, &index, &mut left_out) {
            let text = match &link {
                Link::Url { url, .. } => attr_escape(url),
                _ => String::new(),
            };
            let _ = write!(s, "<a hidden data-after=\"{ms}\" {}>{text}</a>", link_attrs(&link));
        }
        s.push_str("</section>");
        screens.push((i, s));
    }
    // The start screen goes last: it shows until a screen before it is the URL's target.
    screens.sort_by_key(|(i, _)| *i == start);
    let body: String = screens.into_iter().map(|(_, s)| s).collect();
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>\
         html,body{{margin:0;height:100%}}body{{display:flex;align-items:center;justify-content:center;overflow:hidden;background:{}}}\
         .s{{display:none;position:relative;flex:none}}.s:target,.start{{display:block}}.s:target~.start{{display:none}}\
         .s img{{display:block;width:100%;height:100%}}.s a{{position:absolute}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}\
         .s a.late{{left:50%;bottom:12px;transform:translateX(-50%);max-width:90%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;\
         padding:8px 12px;border-radius:6px;background:#fff;color:#000;box-shadow:0 1px 4px #0006;font:13px system-ui,sans-serif}}\
         </style></head><body>{body}<script>{NAV_SCRIPT}</script></body></html>",
        attr_escape(&doc.name),
        background.to_css_hex()
    );
    Ok((html, frames.len(), left_out.into_iter().collect()))
}

/// The `href` (and `target`) attributes of a link.
fn link_attrs(link: &Link) -> String {
    match link {
        Link::Screen(j) => format!("href=\"#s{j}\""),
        // Only entries the page's own links made (see the script) go back to another screen.
        Link::Back => "href=\"javascript:if(history.state)history.back()\"".into(),
        Link::Url { url, new_tab: true } => format!("href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"", attr_escape(url)),
        Link::Url { url, new_tab: false } => format!("href=\"{}\"", attr_escape(url)),
    }
}

/// The link a hotspot's click makes: its first click interaction's first navigate, back or open
/// link action. What the page can't play goes into `left_out`; After delay is `delayed_links`'.
fn link_of(doc: &Document, node: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Option<Link> {
    let mut link = None;
    for it in &doc.node(node)?.interactions {
        if matches!(it.trigger, Trigger::AfterDelay { .. }) {
            continue;
        }
        if !matches!(it.trigger, Trigger::OnClick | Trigger::MouseDown | Trigger::MouseUp) {
            left_out.insert(format!("\u{201c}{}\u{201d} interactions", trigger_kind(&it.trigger)));
            continue;
        }
        if it.delay_secs() > 0.0 {
            left_out.insert("delays (links act at once)".into());
        }
        if it.transition != Transition::Instant {
            left_out.insert("transitions (screens change instantly)".into());
        }
        for a in &it.actions {
            match (&link, action_link(doc, a, index, left_out)) {
                (None, found) => link = found,
                (Some(_), Some(_)) => {
                    left_out.insert("a click's links after its first".into());
                }
                (Some(_), None) => {}
            }
        }
    }
    link
}

/// The After delay interactions in `frame`, on it or any layer in it (the player times them all
/// from when the screen shows): each one's delay in milliseconds and its first navigate, back or
/// open link action.
fn delayed_links(doc: &Document, frame: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Vec<(u32, Link)> {
    let mut out = Vec::new();
    for node in doc.subtree(frame) {
        let Some(n) = doc.node(node) else { continue };
        for it in &n.interactions {
            let Trigger::AfterDelay { ms } = it.trigger else { continue };
            if it.transition != Transition::Instant {
                left_out.insert("transitions (screens change instantly)".into());
            }
            let mut link = None;
            for a in &it.actions {
                match (&link, action_link(doc, a, index, left_out)) {
                    (None, found) => link = found,
                    (Some(_), Some(_)) => {
                        left_out.insert("a delay's links after its first".into());
                    }
                    (Some(_), None) => {}
                }
            }
            out.extend(link.map(|l| (ms, l)));
        }
    }
    out
}

/// The link one action makes; what the page can't play goes into `left_out`.
fn action_link(doc: &Document, a: &Action, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Option<Link> {
    match a {
        Action::Navigate { dest, .. } => {
            if doc.node(*dest).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. })) {
                left_out.insert("returning to a section's last shown frame (links open its first)".into());
            }
            match crate::proto_run::navigate_target(doc, *dest, &HashMap::new()).and_then(|f| index.get(&f)) {
                Some(j) => Some(Link::Screen(*j)),
                None => {
                    left_out.insert("links to frames on other pages or hidden frames".into());
                    None
                }
            }
        }
        Action::Back => Some(Link::Back),
        Action::OpenUrl { url, new_tab } if is_web_link(url) => Some(Link::Url { url: url.clone(), new_tab: *new_tab }),
        Action::OpenUrl { .. } => {
            left_out.insert("links that aren't http, https or mailto".into());
            None
        }
        other => {
            left_out.insert(action_kind(other).into());
            None
        }
    }
}

/// Only links a browser opens as a page or mail: never `javascript:` or `file:` from a document.
fn is_web_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:"].iter().any(|p| u.starts_with(p))
}

fn trigger_kind(t: &Trigger) -> &'static str {
    match t {
        Trigger::OnHover => "While hovering",
        Trigger::OnPress => "While pressing",
        Trigger::OnDrag => "On drag",
        Trigger::MouseEnter => "Mouse enter",
        Trigger::MouseLeave => "Mouse leave",
        Trigger::AfterDelay { .. } => "After delay",
        Trigger::KeyPress { .. } => "Key/Gamepad",
        Trigger::OnClick | Trigger::MouseDown | Trigger::MouseUp => "On click",
    }
}

fn action_kind(a: &Action) -> &'static str {
    match a {
        Action::ScrollTo { .. } => "scroll to",
        Action::OpenOverlay { .. } | Action::SwapOverlay { .. } | Action::CloseOverlay => "overlays",
        Action::ChangeTo { .. } => "change to (interactive components)",
        Action::SetVariable { .. } | Action::SetVariableMode { .. } | Action::Conditional { .. } => "variables and conditionals",
        Action::Navigate { .. } | Action::Back | Action::OpenUrl { .. } => "links",
    }
}

/// `file.exportPrototypeHtml`: the page's prototype as one HTML file.
pub(super) fn export_prototype_html(s: &mut Session, p: &Value) -> Result<Value> {
    let doc = s.doc()?;
    let page = match id(p, "page") {
        Some(pg) if doc.node(pg).is_some_and(Node::is_page) => pg,
        Some(_) => return Err(bad("file.exportPrototypeHtml", "`page` is not a page")),
        None => s.page()?,
    };
    let (html, frames, left_out) = prototype_html(doc, page)?;
    let warnings: Vec<String> = left_out.iter().map(|w| format!("left out: {w}")).collect();
    match string(p, "path") {
        Some(path) => {
            write(&path, html.as_bytes())?;
            Ok(json!({"path": path, "bytes": html.len(), "frames": frames, "warnings": warnings}))
        }
        None => {
            Ok(json!({"format": "html", "frames": frames, "warnings": warnings, "data": base64::engine::general_purpose::STANDARD.encode(&html)}))
        }
    }
}
