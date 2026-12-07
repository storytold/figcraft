//! A prototype as one self-contained HTML file (#2886): every visible top-level frame of a page as
//! an embedded image, its click interactions as links. It opens from a local or network folder in
//! any browser, offline. Screens switch through the URL fragment (`:target`), so the browser's
//! own back and forward buttons and the "Back" action walk the screens shown. Overlays a click
//! opens are hidden layers of the screen, placed as the presenter places them, that the script
//! shows and closes.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_color::Color;
use figcraft_doc::proto::{Action, Overflow, OverlayAnchor, OverlayPosition, Transition, Trigger};
use figcraft_geom::{Rect, Size};

use super::export::export_bytes_with;
use super::*;
use crate::dev::codegen::html::attr_escape;

/// Longest image side: big desktop frames export below 2x rather than as huge files.
const MAX_SIDE: f64 = 8192.0;

/// Overlay layers in one export at most: every place an overlay opens from is a layer of its own.
const MAX_OVERLAYS: usize = 256;

/// Screen links mark the history entry they make, so Back never leaves the prototype for the page
/// it was opened from (that entry, and a `#s…` URL followed from elsewhere, carry no mark). Overlay
/// links (`#o…`) show their layer over the open ones; Close overlay (`#x`), Back, and a click
/// outside an overlay set to close so, close the top one; changing screens closes them all. Only
/// the top overlay can be used: everything else on its screen is `inert` (no clicks, focus or
/// keys) while it is open. Focus moves into an overlay as it opens and back to the link that opened
/// it as it closes. Escape closes the top overlay when a click outside would.
const NAV_SCRIPT: &str = r##"const k=[],f=()=>{const t=k.length?k[k.length-1][0]:null,p=t&&t.parentNode;document.querySelectorAll('.s>*').forEach(e=>{e.inert=!!p&&e.parentNode===p&&e!==t})},c=()=>{const x=k.pop();if(x){x[0].hidden=true;f();x[1].focus()}return!!x},z=()=>{while(c());};document.addEventListener('keydown',e=>{if(e.key==='Escape'&&k.length&&k[k.length-1][0].dataset.out!=null){e.preventDefault();c()}});document.addEventListener('click',e=>{const a=e.target.closest('a'),h=(a&&a.getAttribute('href'))||'';if(h.startsWith('#s')){e.preventDefault();z();if(a.hash!==location.hash){location.hash=a.hash;history.replaceState(1,'')}}else if(h.startsWith('#o')){e.preventDefault();const o=document.getElementById(h.slice(1));if(o&&o.hidden){o.hidden=false;k.push([o,a]);f();o.firstChild.focus()}}else if(h==='#x'||(h.startsWith('javascript:')&&k.length)){e.preventDefault();c()}else if(!a&&k.length){const t=k[k.length-1][0];if(t.dataset.out!=null&&e.target.closest('.d')?.parentNode!==t)c()}});addEventListener('hashchange',z)"##;

/// What one hotspot does in the exported page.
enum Link {
    Screen(usize),
    Back,
    Url { url: String, new_tab: bool },
    Overlay(Overlay),
    CloseOverlay,
}

/// An Open overlay action's settings.
struct Overlay {
    dest: NodeId,
    position: OverlayPosition,
    close_on_outside: bool,
    background: Option<Color>,
    offset: Option<[f64; 2]>,
    anchor: OverlayAnchor,
}

/// What the screens share while their markup is made.
struct Export<'a> {
    doc: &'a Document,
    index: HashMap<NodeId, usize>,
    left_out: BTreeSet<String>,
    /// Each overlay frame's image once; the layers showing it name it by its place here.
    images: Vec<(NodeId, String)>,
    overlays: usize,
}

/// The bounds of `id` when it and everything around it are visible and it has a size.
fn shown_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    if !std::iter::once(id).chain(doc.ancestors(id)).all(|a| doc.node(a).is_some_and(|n| n.visible)) {
        return None;
    }
    doc.world_bounds(id).filter(|b| b.width() > 0.0 && b.height() > 0.0)
}

/// `id`'s image (its bounds are `area`) as base64 PNG, at 2x unless a side gets longer than `MAX_SIDE`.
fn png_of(doc: &Document, id: NodeId, area: Rect) -> Result<String> {
    let setting = ExportSetting { format: ExportFormat::Png, include_bounding_box: true, ..Default::default() };
    let png = export_bytes_with(doc, &[id], &setting, (MAX_SIDE / area.width().max(area.height())).min(2.0))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(png))
}

/// Where overlay `o` of `size` shows on `screen` when the layer at `anchor` opens it, as the
/// presenter places it.
fn place(o: &Overlay, screen: Rect, size: Size, anchor: Rect) -> Rect {
    use OverlayPosition as P;
    let (w, h) = (size.width, size.height);
    let (cx, cy) = (screen.center().x - w / 2.0, screen.center().y - h / 2.0);
    let (x, y) = match (o.anchor.offset(o.position, [anchor.width(), anchor.height()], [w, h]), o.position) {
        (Some([x, y]), _) => (anchor.x0 + x, anchor.y0 + y),
        (None, P::Center) => (cx, cy),
        (None, P::TopLeft) => (screen.x0, screen.y0),
        (None, P::TopCenter) => (cx, screen.y0),
        (None, P::TopRight) => (screen.x1 - w, screen.y0),
        (None, P::BottomLeft) => (screen.x0, screen.y1 - h),
        (None, P::BottomCenter) => (cx, screen.y1 - h),
        (None, P::BottomRight) => (screen.x1 - w, screen.y1 - h),
        (None, P::Manual) => match o.offset {
            Some([dx, dy]) => (anchor.x0 + dx, anchor.y0 + dy),
            // Right below the layer that opened it.
            None => (anchor.x0, anchor.y1),
        },
    };
    Rect::from_origin_size((x, y), size)
}

impl Export<'_> {
    /// The hotspot links of `root`, whose bounds `area` show at `at` on `screen`, each placed in
    /// percent of `area`. The overlays they open go to `layers`; `chain` holds the overlays `root`
    /// is in.
    fn links(&mut self, root: NodeId, area: Rect, at: Rect, screen: Rect, chain: &mut Vec<NodeId>, layers: &mut Vec<String>) -> Result<String> {
        let doc = self.doc;
        let (w, h) = (area.width(), area.height());
        let mut s = String::new();
        let to_screen = at.origin() - area.origin();
        for (node, r) in crate::proto_run::hotspots(doc, root) {
            // An overlay shows only on its screen (see `.o`), and so do its links: past the edge
            // they are neither drawn nor reachable with the keyboard.
            let r = if chain.is_empty() { r } else { (r + to_screen).intersect(screen) - to_screen };
            if r.width() <= 0.0 || r.height() <= 0.0 {
                continue;
            }
            let Some(link) = link_of(doc, node, &self.index, &mut self.left_out) else { continue };
            let target = if matches!(link, Link::Url { new_tab: true, .. }) { " target=\"_blank\" rel=\"noopener noreferrer\"" } else { "" };
            let href = match link {
                Link::Screen(j) => format!("#s{j}"),
                // Only entries the page's own links made (see the script) go back to another screen.
                Link::Back => "javascript:if(history.state)history.back()".into(),
                Link::Url { url, .. } => attr_escape(&url),
                Link::CloseOverlay => "#x".into(),
                Link::Overlay(o) => match self.overlay(&o, r + to_screen, screen, chain, layers)? {
                    Some(n) => format!("#o{n}"),
                    None => continue,
                },
            };
            let pct = |v: f64, of: f64| v / of * 100.0;
            let _ = write!(
                s,
                "<a href=\"{href}\"{target} aria-label=\"{}\" style=\"left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%\"></a>",
                attr_escape(&doc.get(node)?.name),
                pct(r.x0 - area.x0, w),
                pct(r.y0 - area.y0, h),
                pct(r.width(), w),
                pct(r.height(), h)
            );
        }
        Ok(s)
    }

    /// Adds overlay `o`, opened from `anchor` (in `screen` units), to `layers` as a hidden layer of
    /// the screen, after the layers it shows over, and answers its number; None when it can't.
    fn overlay(&mut self, o: &Overlay, anchor: Rect, screen: Rect, chain: &mut Vec<NodeId>, layers: &mut Vec<String>) -> Result<Option<usize>> {
        let doc = self.doc;
        let Some(area) = shown_bounds(doc, o.dest) else {
            self.left_out.insert("overlays of hidden or empty frames".into());
            return Ok(None);
        };
        if chain.contains(&o.dest) {
            self.left_out.insert("overlays opened again from inside themselves".into());
            return Ok(None);
        }
        if self.overlays >= MAX_OVERLAYS {
            self.left_out.insert(format!("overlays after the first {MAX_OVERLAYS}"));
            return Ok(None);
        }
        let at = place(o, screen, area.size(), anchor);
        // Wholly past the screen's edge it would show nothing and nothing in it could close it.
        let seen = at.intersect(screen);
        if seen.width() <= 0.0 || seen.height() <= 0.0 {
            self.left_out.insert("overlays placed wholly off their screen".into());
            return Ok(None);
        }
        let img = match self.images.iter().position(|(d, _)| *d == o.dest) {
            Some(i) => i,
            None => {
                self.images.push((o.dest, png_of(doc, o.dest, area)?));
                self.images.len() - 1
            }
        };
        let n = self.overlays;
        self.overlays += 1;
        let slot = layers.len();
        layers.push(String::new());
        chain.push(o.dest);
        let links = self.links(o.dest, area, at, screen, chain, layers);
        chain.pop();
        let pct = |v: f64, of: f64| v / of * 100.0;
        let (sw, sh) = (screen.width(), screen.height());
        let name = attr_escape(&doc.get(o.dest)?.name);
        // A modal dialog holding the frame's image and, next to it, the frame's links.
        layers[slot] = format!(
            "<div id=\"o{n}\" class=\"o\" hidden{}{}><div class=\"d\" role=\"dialog\" aria-modal=\"true\" tabindex=\"-1\" aria-label=\"{name}\" style=\"left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%\"><span class=\"i i{img}\" role=\"img\" aria-label=\"{name}\"></span>{}</div></div>",
            if o.close_on_outside { " data-out" } else { "" },
            o.background.map(|c| format!(" style=\"background:{}\"", c.to_css_hex())).unwrap_or_default(),
            pct(at.x0 - screen.x0, sw),
            pct(at.y0 - screen.y0, sh),
            pct(at.width(), sw),
            pct(at.height(), sh),
            links?
        );
        Ok(Some(n))
    }
}

/// The HTML for every visible top-level frame of `page`, starting at its first flow (else its first
/// frame), and what the export left out. Errors when the page has no visible frames.
fn prototype_html(doc: &Document, page: NodeId) -> Result<(String, usize, Vec<String>)> {
    let cmd = "file.exportPrototypeHtml";
    let mut doc = doc.in_srgb().into_owned();
    // Instances play their main component's interactions, as in the player.
    crate::proto_run::play_interactions(&mut doc);
    // Zero-size frames have no image, so they are not screens: nothing may start on or link to them.
    let frames: Vec<(NodeId, Rect)> = doc.top_frames(page).into_iter().filter_map(|f| shown_bounds(&doc, f).map(|b| (f, b))).collect();
    if frames.is_empty() {
        return Err(EngineError::Disabled(cmd.into(), "the page has no visible frames with a size".into()));
    }
    let index: HashMap<NodeId, usize> = frames.iter().enumerate().map(|(i, (f, _))| (*f, i)).collect();
    let (background, flows) = match &doc.get(page)?.kind {
        NodeKind::Page { prototype, flows, .. } => (prototype.background, flows.clone()),
        _ => return Err(bad(cmd, "`page` is not a page")),
    };
    let start = flows.iter().find_map(|f| doc.top_level_frame(f.start).and_then(|t| index.get(&t).copied())).unwrap_or(0);
    let mut ex = Export { doc: &doc, index, left_out: BTreeSet::new(), images: Vec::new(), overlays: 0 };
    let mut screens = Vec::with_capacity(frames.len());
    for (i, &(frame, area)) in frames.iter().enumerate() {
        if doc.subtree(frame).iter().any(|n| doc.node(*n).is_some_and(|n| n.overflow != Overflow::None)) {
            ex.left_out.insert("scrolling (screens show at their own size)".into());
        }
        let name = attr_escape(&doc.get(frame)?.name);
        let (w, h) = (area.width(), area.height());
        let mut s = format!(
            "<section id=\"s{i}\" class=\"s{}\" aria-label=\"{name}\" style=\"width:min({w:.2}px,100vw,calc(100vh*{w:.2}/{h:.2}));aspect-ratio:{w:.2}/{h:.2}\"><img alt=\"{name}\" src=\"data:image/png;base64,{}\">",
            if i == start { " start" } else { "" },
            png_of(&doc, frame, area)?
        );
        // The overlays this screen's links open come after them, so they show on top.
        let (screen, mut layers) = (Rect::new(0.0, 0.0, w, h), Vec::new());
        s += &ex.links(frame, area, screen, screen, &mut Vec::new(), &mut layers)?;
        s.extend(layers);
        s.push_str("</section>");
        screens.push((i, s));
    }
    // The start screen goes last: it shows until a screen before it is the URL's target.
    screens.sort_by_key(|(i, _)| *i == start);
    let body: String = screens.into_iter().map(|(_, s)| s).collect();
    let images: String =
        ex.images.iter().enumerate().map(|(i, (_, png))| format!(".i{i}{{background-image:url(data:image/png;base64,{png})}}")).collect();
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>\
         html,body{{margin:0;height:100%}}body{{display:flex;align-items:center;justify-content:center;overflow:hidden;background:{}}}\
         .s{{display:none;position:relative;flex:none}}.s:target,.start{{display:block}}.s:target~.start{{display:none}}\
         .s img{{display:block;width:100%;height:100%}}.s a{{position:absolute}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}\
         .o{{position:absolute;inset:0;overflow:hidden}}.d{{position:absolute}}.d:focus{{outline:none}}.i{{position:absolute;inset:0;background-size:100% 100%}}{images}\
         </style></head><body>{body}<script>{NAV_SCRIPT}</script></body></html>",
        attr_escape(&doc.name),
        background.to_css_hex()
    );
    Ok((html, frames.len(), ex.left_out.into_iter().collect()))
}

/// The link a hotspot's click makes: its first click interaction's first navigate, back, open
/// link, open overlay or close overlay action. What the page can't play goes into `left_out`.
fn link_of(doc: &Document, node: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Option<Link> {
    let mut link = None;
    for it in &doc.node(node)?.interactions {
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
                Action::Back => Some(Link::Back),
                Action::OpenUrl { url, new_tab } if is_web_link(url) => Some(Link::Url { url: url.clone(), new_tab: *new_tab }),
                Action::OpenUrl { .. } => {
                    left_out.insert("links that aren't http, https or mailto".into());
                    None
                }
                &Action::OpenOverlay { dest, position, close_on_outside, background, offset, anchor } => {
                    Some(Link::Overlay(Overlay { dest, position, close_on_outside, background, offset, anchor }))
                }
                Action::CloseOverlay => Some(Link::CloseOverlay),
                other => {
                    left_out.insert(action_kind(other).into());
                    None
                }
            };
            match (&link, found) {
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
        Action::SwapOverlay { .. } => "swap overlay",
        Action::ChangeTo { .. } => "change to (interactive components)",
        Action::SetVariable { .. } | Action::SetVariableMode { .. } | Action::Conditional { .. } => "variables and conditionals",
        Action::Navigate { .. } | Action::Back | Action::OpenUrl { .. } | Action::OpenOverlay { .. } | Action::CloseOverlay => "links",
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
