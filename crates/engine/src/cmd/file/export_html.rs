//! A prototype as one self-contained HTML file (#2886): every visible top-level frame of a page as
//! an embedded image, its click interactions as links. It opens from a local or network folder in
//! any browser, offline. Screens switch through the URL fragment (`:target`), so the browser's
//! own back and forward buttons and the "Back" action walk the screens shown. A navigate link's
//! transition plays as CSS transitions on the two screens' images; going back plays it reversed.
//! Mouse enter and mouse leave follow their link when the pointer enters or leaves the hotspot;
//! while hovering shows its screen over the current one until the pointer leaves the hotspot's
//! place, without a history entry.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_doc::proto::{Action, Direction, Easing, Overflow, Transition, Trigger};
use figcraft_geom::Rect;

use super::export::export_bytes_with;
use super::*;
use crate::dev::codegen::html::attr_escape;

/// Longest image side: big desktop frames export below 2x rather than as huge files.
const MAX_SIDE: f64 = 8192.0;

/// Screen links mark the history entry they make, so Back never leaves the prototype for the page
/// it was opened from (that entry, and a `#s…` URL followed from elsewhere, carry no mark). The mark
/// counts the entries and names the link's transition class (`data-t`) and its reverse (`data-r`):
/// a screen change to a later entry plays the transition of the entry reached, to an earlier one
/// the reverse of the entry left. While one plays, the body has the transition's class (`t3`), the
/// screen left is `out` and the screen shown `in`; `from` puts them where it starts for one style
/// pass. As in the player, both screens move inside the box of the screen shown: it clips its own
/// image, and the screen left is clipped to that box through `--clip` (a dissolve shows both whole).
/// Both screens' hotspots are hidden while it plays (no click or focus on a link that isn't
/// where it is drawn), and come back when it ends or another change cuts it short. Viewers who ask
/// for reduced motion get instant changes.
///
/// Hotspots' `data-enter` and `data-leave` links (`#s…`, `back` or a web link, `-blank` for a new
/// tab, `-t` and `-r` for a screen link's transition classes) and `data-hover` screens follow the
/// pointer by position, as in the player: every hotspot of the screen shown under the pointer
/// (`inside`, top-most first) enters and leaves, and the top-most one that hovers shows its screen
/// (class `hov`) while the pointer stays where it was. They take no clicks (see the style), so a
/// click reaches the top-most clicking hotspot below them. A screen change forgets what the pointer
/// was over without leaving it; only a hotspot hidden under its own hover screen leaves, once the
/// pointer leaves its place or the window. Touch can't hover, and the pointer acts on nothing while
/// a transition plays. `go` says whether it did anything: a Back with nowhere to go doesn't stop
/// the pointer's other triggers, as in the player. A link to the screen under a hover screen just
/// ends the hover, and Back on a hover screen (clicked or not) returns to the screen it was shown
/// over, as the player does; a screen change from a hover screen plays from it.
const NAV_SCRIPT: &str = concat!(
    "const R=matchMedia('(prefers-reduced-motion: reduce)'),b=document.body;",
    "const under=()=>(/^#s\\d+$/.test(location.hash)&&document.querySelector(location.hash))||document.querySelector('.start'),shown=()=>h?h.s:under();",
    "let h=null,inside=[],st=history.state||{i:0},cur=shown(),end;",
    "const go=(t,nt,m)=>{if(t==='back'){if(h)unhover();else if(!history.state)return;else history.back()}",
    "else if(t[0]==='#'){if(h&&t==='#'+under().id)unhover();",
    "else if(t!==location.hash){inside=[];location.hash=t;history.replaceState({i:st.i+1,t:m.t,r:m.r},'')}else return}",
    // Without a click a browser may block the new tab as a pop-up: then the link opens here.
    "else{const w=nt&&window.open(t,'_blank');if(w)w.opener=null;else location.href=t}return 1};",
    "const act=(a,k)=>{const d=a.dataset;return d[k]&&go(d[k],k+'Blank'in d,{t:d[k+'T'],r:d[k+'R']})};",
    "document.addEventListener('click',e=>{const a=e.target.closest('a[href^=\"#s\"],a[data-back]');",
    "if(a){e.preventDefault();go('back'in a.dataset?'back':a.hash,0,a.dataset)}});",
    "const unhover=left=>{if(h){const a=h.a;h.s.classList.remove('hov');b.classList.remove('h');h=null;inside=[];",
    "return left&&act(a,'leave')}};",
    "const track=(x,y)=>{if(end)return;if(h&&!(x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom)&&unhover(1))return;",
    "const hits=x==null?[]:[...shown().querySelectorAll('a')].filter(a=>{const r=a.getBoundingClientRect();",
    "return x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom}).reverse();",
    "const left=inside.filter(a=>!hits.includes(a)),entered=hits.filter(a=>!inside.includes(a));inside=hits;",
    "for(const a of left)if(act(a,'leave'))return;for(const a of entered)if(act(a,'enter'))return;",
    "const top=hits.find(a=>a.dataset.hover),s=top&&!h&&entered.includes(top)&&document.querySelector(top.dataset.hover);",
    "if(s){h={a:top,r:top.getBoundingClientRect(),s};s.classList.add('hov');b.classList.add('h');inside=[]}};",
    "document.addEventListener('pointermove',e=>{if(e.pointerType!=='touch')track(e.clientX,e.clientY)});",
    "document.documentElement.addEventListener('pointerleave',e=>{if(e.pointerType!=='touch')track()});",
    "addEventListener('hashchange',()=>{const f=h?h.s:cur;unhover();inside=[];",
    "const n=history.state||{i:0},t=shown(),k=n.i>st.i?n.t:n.i<st.i?st.r:null;st=n;cur=t;if(end)end();if(k!=null&&f&&t&&f!==t&&!R.matches)play(f,t,'t'+k)});",
    "function play(f,t,c){f.classList.add('out');t.classList.add('in');b.classList.add(c,'from');",
    "const a=t.getBoundingClientRect(),o=f.getBoundingClientRect();f.style.setProperty('--clip',`inset(${a.top-o.top}px ${o.right-a.right}px ${o.bottom-a.bottom}px ${a.left-o.left}px)`);",
    "b.offsetWidth;b.classList.remove('from');",
    "const s=parseFloat(getComputedStyle(t.querySelector('img')).transitionDuration)||0,w=setTimeout(end=()=>{clearTimeout(w);end=null;f.style.removeProperty('--clip');f.classList.remove('out');t.classList.remove('in');b.classList.remove(c)},s*1000+50)}"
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

/// How a navigate link changes screens: its transition, duration (ms) and easing.
type Motion = (Transition, u32, Easing);

/// What one hotspot does in the exported page.
enum Link {
    Screen(usize, Motion),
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
    // Each transition the links play: the key that tells it apart, and its CSS rules.
    let mut motions: Vec<(String, String)> = Vec::new();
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
                    (On::Click, Link::Screen(j, _)) => write!(attrs, " href=\"#s{j}\""),
                    // Only entries the page's own links made (see the script) go back to another screen.
                    (On::Click, Link::Back) => write!(attrs, " href=\"javascript:if(history.state)history.back()\" data-back"),
                    (On::Click, Link::Url { url, new_tab }) => write!(
                        attrs,
                        " href=\"{}\"{}",
                        attr_escape(url),
                        if *new_tab { " target=\"_blank\" rel=\"noopener noreferrer\"" } else { "" }
                    ),
                    (_, Link::Screen(j, _)) => write!(attrs, " data-{name}=\"#s{j}\""),
                    (_, Link::Back) => write!(attrs, " data-{name}=\"back\""),
                    (_, Link::Url { url, new_tab }) => {
                        write!(attrs, " data-{name}=\"{}\"{}", attr_escape(url), if *new_tab { format!(" data-{name}-blank") } else { String::new() })
                    }
                };
                // A screen link's transition and its reverse: `data-t` / `data-r` on a click,
                // `data-enter-t` and so on for the pointer's links. While hovering shows at once.
                if let Link::Screen(_, (tr, ms, easing)) = *link
                    && *on != On::Hover
                {
                    let prefix = if *on == On::Click { String::new() } else { format!("{name}-") };
                    for (attr, tr) in [("t", tr), ("r", tr.reversed())] {
                        if tr != Transition::Instant {
                            let _ = write!(attrs, " data-{prefix}{attr}=\"{}\"", motion_class(&mut motions, tr, ms, easing));
                        }
                    }
                }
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
    let motion_css: String = motions.into_iter().map(|(_, css)| css).collect();
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>\
         html,body{{margin:0;height:100%}}body{{display:flex;align-items:center;justify-content:center;overflow:hidden;background:{}}}\
         .s{{display:none;position:relative;flex:none}}.s:target,.start{{display:block}}.s:target~.start{{display:none}}\
         .s img{{display:block;width:100%;height:100%}}body.h .s{{display:none!important}}body.h .s.hov{{display:block!important}}.s a{{position:absolute}}.s a:not([href]){{pointer-events:none}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}\
         .s.out{{display:block!important;position:absolute;pointer-events:none;clip-path:var(--clip,none)}}.s.in{{overflow:hidden;z-index:1}}\
         .s.in a,.s.out a{{visibility:hidden;pointer-events:none}}{motion_css}\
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
        for a in &it.actions {
            let found = match a {
                Action::Navigate { dest, .. } => {
                    if doc.node(*dest).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. })) {
                        left_out.insert("returning to a section's last shown frame (links open its first)".into());
                    }
                    match crate::proto_run::navigate_target(doc, *dest, &HashMap::new()).and_then(|f| index.get(&f)) {
                        Some(j) => {
                            if on == On::Hover && it.transition != Transition::Instant {
                                left_out.insert("transitions while hovering (its frame shows at once)".into());
                            }
                            let tr = if it.transition == Transition::SmartAnimate {
                                if on != On::Hover {
                                    left_out.insert("smart animate (plays as dissolve)".into());
                                }
                                Transition::Dissolve
                            } else {
                                it.transition
                            };
                            Some(Link::Screen(*j, (tr, it.duration_ms, it.easing)))
                        }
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
                    left_out.insert(
                        "new tabs from mouse enter or leave (where browsers block them as pop-ups, the link opens in the prototype's tab)".into(),
                    );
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

/// The index of the CSS class (`t{index}`) that plays `tr`, adding its rules the first time.
fn motion_class(motions: &mut Vec<(String, String)>, tr: Transition, ms: u32, easing: Easing) -> usize {
    let key = format!("{tr:?} {ms} {easing:?}");
    if let Some(k) = motions.iter().position(|(m, _)| *m == key) {
        return k;
    }
    let k = motions.len();
    motions.push((key, motion_css(k, tr, ms, easing)));
    k
}

/// The rules of transition class `t{k}`, placing the two screens as the player does: offsets are
/// fractions of each screen's own size; the screen shown fades in or moves from where it starts to
/// its place while the screen left moves away from its place.
fn motion_css(k: usize, tr: Transition, ms: u32, easing: Easing) -> String {
    let way = |d: Direction| match d {
        Direction::Left => (-1.0, 0.0),
        Direction::Right => (1.0, 0.0),
        Direction::Top => (0.0, -1.0),
        Direction::Bottom => (0.0, 1.0),
    };
    let times = |(x, y): (f64, f64), f: f64| (x * f, y * f);
    // Where the screen shown starts (and whether it fades in), where the screen left ends, and
    // whether the screen left is drawn on top.
    let ((to, fade), from, from_on_top) = match tr {
        Transition::Instant => return String::new(),
        Transition::Dissolve | Transition::SmartAnimate => (((0.0, 0.0), true), (0.0, 0.0), false),
        Transition::MoveIn { direction } => ((times(way(direction), -1.0), false), (0.0, 0.0), false),
        Transition::MoveOut { direction } => (((0.0, 0.0), false), way(direction), true),
        Transition::Push { direction } => ((times(way(direction), -1.0), false), way(direction), false),
        Transition::SlideIn { direction } => ((times(way(direction), -1.0), false), times(way(direction), 0.3), false),
        Transition::SlideOut { direction } => ((times(way(direction), -0.3), false), way(direction), true),
    };
    let translate = |(x, y): (f64, f64)| format!("translate({}%,{}%)", num(x * 100.0), num(y * 100.0));
    let t = format!(".t{k}");
    let secs = num(easing.seconds(ms));
    let curve = easing_css(easing);
    let mut css = format!("{t}:not(.from) .in img,{t}:not(.from) .out img{{");
    if curve.starts_with("linear(") {
        // Browsers without `linear()` drop the declaration after this one and keep this.
        let _ = write!(css, "transition:transform {secs}s ease-out,opacity {secs}s ease-out;");
    }
    let _ = write!(css, "transition:transform {secs}s {curve},opacity {secs}s {curve}}}");
    let _ = write!(css, "{t}.from .in img{{transform:{}{}}}", translate(to), if fade { ";opacity:0" } else { "" });
    if from != (0.0, 0.0) {
        let _ = write!(css, "{t} .out img{{transform:{}}}{t}.from .out img{{transform:none}}", translate(from));
    }
    if from_on_top {
        let _ = write!(css, "{t} .out{{z-index:2}}");
    }
    if fade {
        // A dissolve moves nothing: the screen left shows whole under the one fading in.
        let _ = write!(css, "{t} .s.out{{clip-path:none}}");
    }
    css
}

/// An easing as a CSS timing function: the curves as `cubic-bezier`, the springs sampled into
/// `linear()` over the time they take to settle.
fn easing_css(easing: Easing) -> String {
    let bezier = |x1: f64, y1: f64, x2: f64, y2: f64| {
        let fin = |v: f64, d: f64| if v.is_finite() { v } else { d };
        format!(
            "cubic-bezier({},{},{},{})",
            num(fin(x1, 0.42).clamp(0.0, 1.0)),
            num(fin(y1, 0.0).clamp(-10.0, 10.0)),
            num(fin(x2, 0.58).clamp(0.0, 1.0)),
            num(fin(y2, 1.0).clamp(-10.0, 10.0))
        )
    };
    match easing {
        Easing::Linear => "linear".into(),
        Easing::EaseIn => bezier(0.32, 0.0, 0.67, 0.0),
        Easing::EaseOut => bezier(0.33, 1.0, 0.68, 1.0),
        Easing::EaseInOut => bezier(0.65, 0.0, 0.35, 1.0),
        Easing::EaseInBack => bezier(0.36, 0.0, 0.66, -0.56),
        Easing::EaseOutBack => bezier(0.34, 1.56, 0.64, 1.0),
        Easing::EaseInOutBack => bezier(0.68, -0.6, 0.32, 1.6),
        Easing::CustomBezier { x1, y1, x2, y2 } => bezier(x1, y1, x2, y2),
        Easing::Gentle | Easing::Quick | Easing::Bouncy | Easing::Slow | Easing::CustomSpring { .. } => {
            const STEPS: u32 = 40;
            let points: Vec<String> = (0..=STEPS).map(|i| num(easing.eval(f64::from(i) / f64::from(STEPS)))).collect();
            format!("linear({})", points.join(","))
        }
    }
}

/// A CSS number: at most three decimals, without trailing zeros or a negative zero.
fn num(v: f64) -> String {
    let s = format!("{:.3}", if v.is_finite() { v } else { 0.0 });
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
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
        Trigger::AfterVideoEnds | Trigger::VideoTime { .. } => "Video",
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
        Action::Video { .. } => "video playback",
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
