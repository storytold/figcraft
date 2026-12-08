//! A prototype as one self-contained HTML file (#2886): every visible top-level frame of a page as
//! an embedded image, its click interactions as links. It opens from a local or network folder in
//! any browser, offline. Screens switch through the URL fragment (`:target`), so the browser's
//! own back and forward buttons and the "Back" action walk the screens shown. Mouse enter and mouse
//! leave follow their link when the pointer enters or leaves the hotspot; while hovering shows its
//! screen over the current one until the pointer leaves the hotspot's place, without a history entry.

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
/// Hotspots' `data-enter` and `data-leave` links (`#s…`, `back` or a web link, `-blank` for a new
/// tab) and `data-hover` screens follow the pointer by position, as in the player: every hotspot of
/// the screen shown under the pointer (`inside`, top-most first) enters and leaves, and the top-most
/// one that hovers shows its screen (class `hov`) while the pointer stays where it was. They take no
/// clicks (see the style), so a click reaches the top-most clicking hotspot below them. A screen
/// change forgets what the pointer was over without leaving it; only a hotspot hidden under its own
/// hover screen leaves, once the pointer leaves its place or the window. Touch can't hover. `go`
/// says whether it did anything: a Back with nowhere to go doesn't stop the pointer's other
/// triggers, as in the player. A link to the screen under a hover screen just ends the hover, and
/// Back on a hover screen (clicked or not) returns to the screen it was shown over, as the player does.
const NAV_SCRIPT: &str = concat!(
    "let h=null,inside=[];",
    "const go=(t,b)=>{if(t==='back'){if(h)unhover();else if(!history.state)return;else history.back()}",
    "else if(t[0]==='#'){if(t!==location.hash){inside=[];location.hash=t;history.replaceState(1,'')}else if(h)unhover();else return}",
    "else if(b)window.open(t,'_blank','noopener');else location.href=t;return 1};",
    "const act=(a,k)=>{const d=a.dataset;return d[k]&&go(d[k],k+'Blank'in d)};",
    "document.addEventListener('click',e=>{const a=e.target.closest('a[href^=\"#s\"],a[data-back]');",
    "if(a){e.preventDefault();go('back'in a.dataset?'back':a.hash)}});",
    "const shown=()=>h?h.s:(/^#s\\d+$/.test(location.hash)&&document.querySelector(location.hash))||document.querySelector('.start');",
    "const unhover=left=>{if(h){const a=h.a;h.s.classList.remove('hov');document.body.classList.remove('h');h=null;inside=[];",
    "return left&&act(a,'leave')}};",
    "const track=(x,y)=>{if(h&&!(x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom)&&unhover(1))return;",
    "const hits=x==null?[]:[...shown().querySelectorAll('a')].filter(a=>{const r=a.getBoundingClientRect();",
    "return x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom}).reverse();",
    "const left=inside.filter(a=>!hits.includes(a)),entered=hits.filter(a=>!inside.includes(a));inside=hits;",
    "for(const a of left)if(act(a,'leave'))return;for(const a of entered)if(act(a,'enter'))return;",
    "const top=hits.find(a=>a.dataset.hover),s=top&&!h&&entered.includes(top)&&document.querySelector(top.dataset.hover);",
    "if(s){h={a:top,r:top.getBoundingClientRect(),s};s.classList.add('hov');document.body.classList.add('h');inside=[]}};",
    "document.addEventListener('pointermove',e=>{if(e.pointerType!=='touch')track(e.clientX,e.clientY)});",
    "document.documentElement.addEventListener('pointerleave',e=>{if(e.pointerType!=='touch')track()});",
    "addEventListener('hashchange',()=>{unhover();inside=[]})"
);

/// The trigger a hotspot's link answers to in the exported page.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Click,
    Enter,
    Leave,
    Hover,
}

impl On {
    fn of(t: &Trigger) -> Option<On> {
        match t {
            Trigger::OnClick | Trigger::MouseDown | Trigger::MouseUp => Some(On::Click),
            Trigger::MouseEnter => Some(On::Enter),
            Trigger::MouseLeave => Some(On::Leave),
            Trigger::OnHover => Some(On::Hover),
            _ => None,
        }
    }

    /// The name of the `data-` attribute holding the link (clicks use `href`).
    fn attr(self) -> &'static str {
        match self {
            On::Click => "href",
            On::Enter => "enter",
            On::Leave => "leave",
            On::Hover => "hover",
        }
    }

    fn name(self) -> &'static str {
        match self {
            On::Click => "a click",
            On::Enter => "a mouse enter",
            On::Leave => "a mouse leave",
            On::Hover => "a while hovering",
        }
    }
}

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
            let links = links_of(&doc, node, &index, &mut left_out);
            if links.is_empty() {
                continue;
            }
            let mut attrs = String::new();
            for (on, link) in &links {
                let name = on.attr();
                let _ = match (on, link) {
                    (On::Click, Link::Screen(j)) => write!(attrs, " href=\"#s{j}\""),
                    // Only entries the page's own links made (see the script) go back to another screen.
                    (On::Click, Link::Back) => write!(attrs, " href=\"javascript:if(history.state)history.back()\" data-back"),
                    (On::Click, Link::Url { url, new_tab }) => write!(
                        attrs,
                        " href=\"{}\"{}",
                        attr_escape(url),
                        if *new_tab { " target=\"_blank\" rel=\"noopener noreferrer\"" } else { "" }
                    ),
                    (_, Link::Screen(j)) => write!(attrs, " data-{name}=\"#s{j}\""),
                    (_, Link::Back) => write!(attrs, " data-{name}=\"back\""),
                    (_, Link::Url { url, new_tab }) => {
                        write!(attrs, " data-{name}=\"{}\"{}", attr_escape(url), if *new_tab { format!(" data-{name}-blank") } else { String::new() })
                    }
                };
            }
            let pct = |v: f64, of: f64| v / of * 100.0;
            let _ = write!(
                s,
                "<a{attrs} aria-label=\"{}\" style=\"left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%\"></a>",
                attr_escape(&doc.get(node)?.name),
                pct(r.x0 - area.x0, w),
                pct(r.y0 - area.y0, h),
                pct(r.width(), w),
                pct(r.height(), h)
            );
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
         .s img{{display:block;width:100%;height:100%}}body.h .s{{display:none!important}}body.h .s.hov{{display:block!important}}.s a{{position:absolute}}.s a:not([href]){{pointer-events:none}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}\
         </style></head><body>{body}<script>{NAV_SCRIPT}</script></body></html>",
        attr_escape(&doc.name),
        background.to_css_hex()
    );
    Ok((html, frames.len(), left_out.into_iter().collect()))
}

/// The links a hotspot makes, at most one per trigger: for each of click (or mouse down / up),
/// mouse enter, mouse leave and while hovering, its first interaction's first navigate, back or
/// open link action (while hovering: navigate only). What the page can't play goes into `left_out`.
fn links_of(doc: &Document, node: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Vec<(On, Link)> {
    let mut links: Vec<(On, Link)> = Vec::new();
    let Some(n) = doc.node(node) else { return links };
    for it in &n.interactions {
        let Some(on) = On::of(&it.trigger) else {
            left_out.insert(format!("\u{201c}{}\u{201d} interactions", trigger_kind(&it.trigger)));
            continue;
        };
        if it.delay_secs() > 0.0 {
            left_out.insert("delays (links act at once)".into());
        }
        if it.transition != Transition::Instant {
            left_out.insert("transitions (screens change instantly)".into());
        }
        for a in &it.actions {
            let found = match a {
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
                Action::Back | Action::OpenUrl { .. } if on == On::Hover => {
                    left_out.insert("back and open link while hovering (it shows a frame)".into());
                    None
                }
                Action::Back => Some(Link::Back),
                Action::OpenUrl { url, new_tab: true } if is_web_link(url) && on != On::Click => {
                    left_out.insert("new tabs from mouse enter or leave (browsers may block them as pop-ups)".into());
                    Some(Link::Url { url: url.clone(), new_tab: true })
                }
                Action::OpenUrl { url, new_tab } if is_web_link(url) => Some(Link::Url { url: url.clone(), new_tab: *new_tab }),
                Action::OpenUrl { .. } => {
                    left_out.insert("links that aren't http, https or mailto".into());
                    None
                }
                other => {
                    left_out.insert(action_kind(other).into());
                    None
                }
            };
            let Some(found) = found else { continue };
            if links.iter().any(|(o, _)| *o == on) {
                left_out.insert(format!("{}'s links after its first", on.name()));
            } else {
                links.push((on, found));
            }
        }
    }
    links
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
