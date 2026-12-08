//! A prototype as one self-contained HTML file (#2886): every visible top-level frame of a page as
//! an embedded image, its click interactions as links. It opens from a local or network folder in
//! any browser, offline. Screens switch through the URL fragment (`:target`), so the browser's
//! own back and forward buttons and the "Back" action walk the screens shown. A navigate link's
//! transition plays as CSS transitions on the two screens' images; going back plays it reversed.
//! A screen bigger than its device's screen, or with content past its edges on an axis its
//! overflow scrolls, scrolls inside a box the size of what the player shows of it. Its fixed and
//! sticky layers are images of their own over that box: fixed ones stay put, sticky ones stop at
//! its edge.
//! Mouse enter and mouse leave follow their link when the pointer enters or leaves the hotspot;
//! while hovering shows its screen over the current one until the pointer leaves the hotspot's
//! place, without a history entry.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_doc::proto::{Action, Device, Direction, Easing, Interaction, Overflow, ScrollPosition, Transition, Trigger};
use figcraft_doc::{Constraints, HConstraint, VConstraint};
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
/// pass. What moves is each screen's `.m`: its image, or the box a scrolling screen scrolls in
/// (keeping its scroll position). As in the player, both screens move inside the box of the
/// screen shown: it clips its own image, and the screen left is clipped to that box through `--clip` (a dissolve shows both whole).
/// Both screens' hotspots are hidden while it plays (no click or focus on a link that isn't
/// where it is drawn), and come back when it ends or another change cuts it short. Viewers who ask
/// for reduced motion get instant changes.
///
/// Each time a screen shows, its After delay links start their timers (`arm`), counted from then.
/// Following a link cancels them at once (`stop`), and a timer only acts while its own screen
/// still shows and no screen change came in between (`g`), so a timer due in the same moment
/// can't follow a link of the screen that just went away. Long delays wait in steps the browser's
/// timer can hold. A delayed link is followed as a click on it, and changes screens instantly: a
/// screen link carries no transition, and the screen change a delayed Back makes (`q`) skips the
/// reverse of the entry it leaves. A new tab the browser blocks without a click shows the link
/// instead, for the viewer to click. A history entry the script didn't arm itself (`on` holds the one it did, none after a
/// cancel) arms its screen when it shows, also when it shows the same screen as the last, as the
/// start screen's entries with and without a fragment do. Leaving the page (a link in the same
/// tab) cancels the timers; when the browser brings the page back from its cache, the screen's
/// delays count again from then.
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
/// over, as the player does; a screen change from a hover screen plays from it. On a scrolling
/// screen a hotspot counts only where it is in view, and scrolling under a still pointer enters
/// and leaves hotspots as moving it would. A hover screen is no screen change: the delays of the
/// screen under it keep counting, and one that runs out ends the hover first.
///
/// Screens list the sections around them (`data-g`), and `last` keeps the screen shown last in each
/// section: a link to a section (its `data-g`, `data-enter-g` and so on) opens that screen, else
/// the section's first (the link's own screen). A hover screen counts as shown, as in the player.
const NAV_SCRIPT: &str = concat!(
    "const R=matchMedia('(prefers-reduced-motion: reduce)'),b=document.body;",
    "const under=()=>document.querySelector('.s:target')||document.querySelector('.start'),shown=()=>h?h.s:under();",
    "const last={},seen=t=>{const s=t?.dataset?.g;if(s)for(const d of s.split(' '))last[d]=t.id};",
    "let h=null,inside=[],st=history.state||{i:0},cur=shown(),end,tm=[],g=0,on,q=0;seen(cur);",
    "const stop=()=>{tm.forEach(clearTimeout);tm=[];g++;on=null};",
    "const fire=a=>{if(h)unhover();if(!a.target){q=a.href.startsWith('javascript:')&&!!history.state;return a.click()}",
    "const w=open(a.href,'_blank');if(w)w.opener=null;else{a.hidden=false;a.className='late'}};",
    "const arm=()=>{stop();document.querySelectorAll('.late').forEach(a=>{a.hidden=true;a.className=''});on=location.hash;const s=under(),k=g;",
    "s.querySelectorAll('a[data-after]').forEach(a=>{const at=performance.now()+ +a.dataset.after;",
    "const w=()=>{if(k!==g||under()!==s)return;const r=at-performance.now();if(r>0)tm.push(setTimeout(w,Math.min(r,2e9)));else fire(a)};",
    "tm.push(setTimeout(w,Math.min(+a.dataset.after,2e9)))})};",
    "const go=(t,nt,m)=>{if(t==='back'){if(h)unhover();else if(!history.state)return;else{stop();history.back()}}",
    "else if(t[0]==='#'){if(m.g&&last[m.g])t='#'+last[m.g];if(h&&t==='#'+under().id)unhover();",
    "else if(t!==location.hash){inside=[];location.hash=t;history.replaceState({i:st.i+1,t:m.t,r:m.r},'');arm()}else return}",
    // Without a click a browser may block the new tab as a pop-up: then the link opens here.
    "else{const w=nt&&open(t,'_blank');if(w)w.opener=null;else location.href=t}return 1};",
    "const act=(a,k)=>{const d=a.dataset;return d[k]&&go(d[k],k+'Blank'in d,{t:d[k+'T'],r:d[k+'R'],g:d[k+'G']})};",
    // Back is the only `javascript:` link.
    "document.addEventListener('click',e=>{const a=e.target.closest('a');if(!a||a.target)return;",
    "const back=a.href.startsWith('javascript:');if(back||a.matches('[href^=\"#s\"]')){e.preventDefault();go(back?'back':a.hash,0,a.dataset)}});",
    "const unhover=left=>{if(h){const a=h.a;h.s.classList.remove('hov');b.classList.remove('h');h=null;inside=[];",
    "return left&&act(a,'leave')}};",
    // A hotspot counts only where it shows: inside the box its screen scrolls in, if it has one.
    "const clip=(r,v)=>({left:Math.max(r.left,v.left),top:Math.max(r.top,v.top),right:Math.min(r.right,v.right),bottom:Math.min(r.bottom,v.bottom)});",
    "let px,py;const track=(x,y)=>{if(end)return;px=x;py=y;if(h&&!(x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom)&&unhover(1))return;",
    "const sh=shown(),v=(sh.querySelector('.v')||sh).getBoundingClientRect();",
    "const hits=x==null?[]:[...sh.querySelectorAll('a:not([data-after])')].filter(a=>{const r=clip(a.getBoundingClientRect(),v);",
    "return x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom}).reverse();",
    "const left=inside.filter(a=>!hits.includes(a)),entered=hits.filter(a=>!inside.includes(a));inside=hits;",
    "for(const a of left)if(act(a,'leave'))return;for(const a of entered)if(act(a,'enter'))return;",
    // A hover to a section shows the screen shown last in it; the screen it shows counts as shown.
    "const top=hits.find(a=>a.dataset.hover),d=top&&top.dataset,to=d&&(d.hoverG&&last[d.hoverG]?'#'+last[d.hoverG]:d.hover);",
    "const s=to&&!h&&entered.includes(top)&&to!=='#'+under().id&&document.querySelector(to);",
    "if(s){h={a:top,r:clip(top.getBoundingClientRect(),v),s};seen(s);s.classList.add('hov');b.classList.add('h');inside=[]}};",
    "document.addEventListener('pointermove',e=>{if(e.pointerType!=='touch')track(e.clientX,e.clientY)});",
    // Scrolling moves hotspots under a pointer that stays still.
    "document.addEventListener('scroll',()=>{if(px!=null)track(px,py)},true);",
    "document.documentElement.addEventListener('pointerleave',e=>{if(e.pointerType!=='touch')track()});",
    "addEventListener('hashchange',()=>{const f=h?h.s:cur;unhover();inside=[];",
    "const n=history.state||{i:0},t=shown(),k=q?null:n.i>st.i?n.t:n.i<st.i?st.r:null;q=0;st=n;cur=t;seen(t);if(end)end();if(k!=null&&f&&t&&f!==t&&!R.matches)play(f,t,'t'+k);",
    "if(location.hash!==on)arm()});",
    "addEventListener('pagehide',stop);addEventListener('pageshow',e=>{if(e.persisted){q=0;arm()}});arm();",
    "function play(f,t,c){f.classList.add('out');t.classList.add('in');b.classList.add(c,'from');",
    "const a=t.getBoundingClientRect(),o=f.getBoundingClientRect();f.style.setProperty('--clip',`inset(${a.top-o.top}px ${o.right-a.right}px ${o.bottom-a.bottom}px ${a.left-o.left}px)`);",
    "b.offsetWidth;b.classList.remove('from');",
    "const s=parseFloat(getComputedStyle(t.querySelector('.m')).transitionDuration)||0,w=setTimeout(end=()=>{clearTimeout(w);end=null;f.style.removeProperty('--clip');f.classList.remove('out');t.classList.remove('in');b.classList.remove(c)},s*1000+50)}"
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

/// What one hotspot does in the exported page. A link to a screen keeps how it plays and the
/// section it goes to, if any (which may open another of that section's screens).
enum Link {
    Screen(usize, Motion, Option<NodeId>),
    Back,
    Url { url: String, new_tab: bool },
}

/// A fixed or sticky layer of a scrolling screen, drawn as an image of its own: where it is on the
/// page (`bounds`, its geometry, places it as the player does; `paint`, what it draws with its
/// shadows and strokes, is what its image covers), how it keeps to the screen's edges, and the
/// links in it. A sticky layer also keeps the scrolling layers above it in the frame (`above`, up
/// to the next sticky layer) and their image and links, so they still draw over it.
struct Pinned {
    layer: NodeId,
    at: ScrollPosition,
    bounds: Rect,
    paint: Rect,
    img: String,
    constraints: Constraints,
    links: String,
    above: Vec<NodeId>,
    above_img: String,
    above_links: String,
}

/// Where a hotspot's link goes in a scrolling screen: into the content below every sticky layer,
/// into a fixed or sticky layer, or among the scrolling layers above a sticky one.
#[derive(Clone, Copy)]
enum Holder {
    Content,
    Layer(usize),
    Above(usize),
}

/// The fixed and sticky layers of scrolling `frame` (its direct children, as in the player), each
/// drawn alone at `scale`, and the images of the scrolling layers above each sticky one (the whole
/// frame's size, without its own fills, strokes and effects). Leaves them all hidden in `doc`, so
/// the frame's image is the content under every sticky layer and nothing shows twice.
fn pin_layers(doc: &mut Document, frame: NodeId, scale: f64) -> Result<Vec<Pinned>> {
    let children = doc.get(frame)?.children.clone();
    // Without the bounding box, an image covers what the layer paints: its shadow too.
    let painted = ExportSetting { format: ExportFormat::Png, ..Default::default() };
    let png_img = |alt: &str, png: Vec<u8>, class: &str| {
        format!("<img{class} alt=\"{}\" src=\"data:image/png;base64,{}\">", attr_escape(alt), base64::engine::general_purpose::STANDARD.encode(png))
    };
    let mut layers: Vec<Pinned> = Vec::new();
    for &c in &children {
        let Some(n) = doc.node(c).filter(|n| n.visible) else { continue };
        if n.scroll_position == ScrollPosition::Scrolls {
            if let Some(p) = layers.iter_mut().rev().find(|p| p.at == ScrollPosition::Sticky) {
                p.above.push(c);
            }
            continue;
        }
        let (at, constraints, name) = (n.scroll_position, n.constraints, n.name.clone());
        let Some(bounds) = doc.world_bounds(c).filter(|b| b.width() > 0.0 && b.height() > 0.0) else { continue };
        let Some(paint) = super::export::export_area(doc, &[c], &painted).filter(|b| b.width() > 0.0 && b.height() > 0.0) else { continue };
        let img = png_img(&name, export_bytes_with(doc, &[c], &painted, scale)?, "");
        let (links, above, above_img, above_links) = (String::new(), Vec::new(), String::new(), String::new());
        layers.push(Pinned { layer: c, at, bounds, paint, img, constraints, links, above, above_img, above_links });
    }
    for p in &layers {
        doc.get_mut(p.layer)?.visible = false;
    }
    // The scrolling layers above each sticky one: the frame with only them showing, without its own
    // paint (under the content's image).
    let whole = ExportSetting { format: ExportFormat::Png, include_bounding_box: true, ..Default::default() };
    let shown: Vec<(NodeId, bool)> = children.iter().map(|c| (*c, doc.node(*c).is_some_and(|n| n.visible))).collect();
    let n = doc.get(frame)?;
    let own_paint = (n.fills.clone(), n.strokes.clone(), n.effects.clone());
    for k in 0..layers.len() {
        if layers[k].above.is_empty() {
            continue;
        }
        for &(c, vis) in &shown {
            doc.get_mut(c)?.visible = vis && layers[k].above.contains(&c);
        }
        let n = doc.get_mut(frame)?;
        (n.fills, n.strokes, n.effects) = (Vec::new(), Vec::new(), Vec::new());
        layers[k].above_img = png_img("", export_bytes_with(doc, &[frame], &whole, scale)?, " class=\"o\"");
    }
    // The content under every sticky layer.
    for &(c, vis) in &shown {
        doc.get_mut(c)?.visible = vis && !layers.iter().any(|p| p.above.contains(&c));
    }
    let n = doc.get_mut(frame)?;
    (n.fills, n.strokes, n.effects) = own_paint;
    Ok(layers)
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
    let (background, flows, device) = match &doc.get(page)?.kind {
        NodeKind::Page { prototype, flows, .. } => (prototype.background, flows.clone(), prototype.device()),
        _ => return Err(bad(cmd, "`page` is not a page")),
    };
    let start = flows.iter().find_map(|f| doc.top_level_frame(f.start).and_then(|t| index.get(&t).copied())).unwrap_or(0);
    // The sections around each screen, numbered in the order they're met; the page's script keeps
    // the screen shown last in each of them.
    let mut groups: HashMap<NodeId, usize> = HashMap::new();
    let screen_groups: Vec<Vec<usize>> = frames
        .iter()
        .map(|(f, _)| {
            doc.ancestors(*f)
                .into_iter()
                .filter(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. })))
                .map(|a| {
                    let next = groups.len();
                    *groups.entry(a).or_insert(next)
                })
                .collect()
        })
        .collect();
    let mut left_out = BTreeSet::new();
    let mut screens = Vec::with_capacity(frames.len());
    // Each transition the links play: the key that tells it apart, and its CSS rules.
    let mut motions: Vec<(String, String)> = Vec::new();
    for (i, &(frame, mut area)) in frames.iter().enumerate() {
        if doc.subtree(frame).iter().any(|n| *n != frame && doc.node(*n).is_some_and(|n| n.overflow != Overflow::None)) {
            left_out.insert("scrolling inside screens (those frames show as they are)".into());
        }
        // A scrolling screen shows `view` of its content: the frame grows to the content, so its
        // image and hotspots cover all of it, and the box it scrolls in has the size of `view`.
        let scroll = scroll_area(&doc, frame, device.as_ref());
        // The frame's own size: fixed layers keep to the edges of the part of it a screen shows.
        let own = (doc.get(frame)?.width, doc.get(frame)?.height);
        // A scrolling screen's fixed and sticky layers, each as an image of its own over the content.
        if let Some((_, (cw, ch))) = scroll {
            let n = doc.get_mut(frame)?;
            (n.width, n.height) = (cw, ch);
            area = doc.world_bounds(frame).unwrap_or(area);
        }
        let setting = ExportSetting { format: ExportFormat::Png, include_bounding_box: true, ..Default::default() };
        let scale = (MAX_SIDE / area.width().max(area.height())).min(2.0);
        let hot = crate::proto_run::hotspots(&doc, frame);
        let mut layers = if scroll.is_some() { pin_layers(&mut doc, frame, scale)? } else { Vec::new() };
        let png = export_bytes_with(&doc, &[frame], &setting, scale)?;
        let name = attr_escape(&doc.get(frame)?.name);
        let (w, h) = (area.width(), area.height());
        let (vw, vh) = scroll.map_or((w, h), |(view, _)| view);
        let img = format!("<img alt=\"{name}\" src=\"data:image/png;base64,{}\"", base64::engine::general_purpose::STANDARD.encode(png));
        let in_groups = match screen_groups[i].as_slice() {
            [] => String::new(),
            g => format!(" data-g=\"{}\"", g.iter().map(usize::to_string).collect::<Vec<_>>().join(" ")),
        };
        let mut s = format!(
            "<section id=\"s{i}\" class=\"s{}\"{in_groups} aria-label=\"{name}\" style=\"width:min({vw:.2}px,100vw,calc(100vh*{vw:.2}/{vh:.2}));aspect-ratio:{vw:.2}/{vh:.2}\">",
            if i == start { " start" } else { "" },
        );
        if scroll.is_some() {
            // The content scales with the screen; links sit in it, so they scroll with the image.
            // The box keeps the browser's scrollbars and takes keyboard focus, so arrow keys and
            // page keys scroll it too. A scrollbar takes room from the box: the content is sized
            // along an axis that scrolls only when the other one doesn't, so it shrinks a little to
            // fit the room left on the axis that can't scroll rather than hide its edge there
            // (a frame that scrolls only sideways takes the box's height, not its width).
            let axis = |content: f64, view: f64| if content > view { "auto" } else { "hidden" };
            let size = if h > vh { format!("width:{}%", num(w / vw * 100.0)) } else { "height:100%".into() };
            let _ = write!(
                s,
                "<div class=\"v m\" tabindex=\"0\" role=\"region\" aria-label=\"{name}\" style=\"overflow:{} {}\"><div class=\"c\" style=\"{size};aspect-ratio:{w:.2}/{h:.2}\">{img}>",
                axis(w, vw),
                axis(h, vh),
            );
        } else {
            let _ = write!(s, "{img} class=\"m\">");
        }
        for (node, r) in hot {
            // A link in a fixed or sticky layer goes with that layer's image, one in a layer above a
            // sticky one with that layer's image (so it stays above the sticky one's links).
            let holder = holder_of(&doc, frame, node, &layers);
            // Layers past the image (a frame that doesn't clip its content) have nothing drawn
            // there: their links stay inside the image, so they don't stretch what scrolls.
            let within = if let Holder::Layer(o) = holder { layers[o].paint } else { area };
            let r = r.intersect(within);
            if !(r.width() > 0.0 && r.height() > 0.0) {
                continue;
            }
            let Some(tag) = link_tag(&doc, node, &index, &groups, &mut motions, &mut left_out)? else { continue };
            let out = match holder {
                Holder::Layer(o) => &mut layers[o].links,
                Holder::Above(o) => &mut layers[o].above_links,
                Holder::Content => &mut s,
            };
            let _ = write!(
                out,
                "{tag} style=\"left:{:.3}%;top:{:.3}%;width:{:.3}%;height:{:.3}%\"></a>",
                pct(r.x0 - within.x0, within.width()),
                pct(r.y0 - within.y0, within.height()),
                pct(r.width(), within.width()),
                pct(r.height(), within.height())
            );
        }
        sticky_html(&mut s, &layers, area, (vw, vh));
        if scroll.is_some() {
            s.push_str("</div>");
            fixed_html(&mut s, &layers, area, (vw, vh), own);
            s.push_str("</div>");
        }
        // After delay: a hidden link the script follows once the screen has shown for its delay. A
        // web link carries its address, shown when the browser blocks the tab the delay opens (on
        // the screen, outside what scrolls).
        for (ms, link) in delayed_links(&doc, frame, &index, &mut left_out) {
            let text = match &link {
                Link::Url { url, .. } => attr_escape(url),
                _ => String::new(),
            };
            let _ = write!(s, "<a hidden data-after=\"{ms}\" {}>{text}</a>", link_attrs(&link, &groups, &mut motions));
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
         .s img{{display:block;width:100%;height:100%}}body.h .s{{display:none!important}}body.h .s.hov{{display:block!important}}.s a{{position:absolute}}.s a:not([href]){{pointer-events:none}}\
         .v{{width:100%;height:100%;container-type:size}}.c{{position:relative}}\
         .k{{position:absolute;pointer-events:none}}.k>div{{position:sticky}}.f{{position:sticky;left:0;bottom:0;height:0;pointer-events:none}}.f>div{{position:absolute}}.k a,.f a{{pointer-events:auto}}.c>.o{{position:absolute;left:0;top:0;pointer-events:none}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}.v:focus-visible{{outline:2px solid #0d99ff;outline-offset:-2px}}\
         .s a.late{{left:50%;bottom:12px;transform:translateX(-50%);max-width:90%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;\
         padding:8px 12px;border-radius:6px;background:#fff;color:#000;box-shadow:0 1px 4px #0006;font:13px system-ui,sans-serif}}\
         .s.out{{display:block!important;position:absolute;pointer-events:none;clip-path:var(--clip,none)}}.s.in{{overflow:hidden;z-index:1}}\
         .s.in a,.s.out a{{visibility:hidden;pointer-events:none}}{motion_css}\
         </style></head><body>{body}<script>{NAV_SCRIPT}</script></body></html>",
        attr_escape(&doc.name),
        background.to_css_hex()
    );
    Ok((html, frames.len(), left_out.into_iter().collect()))
}

/// Percent of `of`.
fn pct(v: f64, of: f64) -> f64 {
    v / of * 100.0
}

/// The sticky `layers` of a screen whose content fills `area` and scrolls in a box of `view`
/// (page units), written into the content. A sticky layer scrolls with the content until it
/// reaches the box's edge on an axis that scrolls, then stays there to the end, as in the player.
/// Its own box (CSS `position: sticky`) sits in one reaching from its place to the content's end,
/// the room it can stick in; a layer that starts before the content's edge just scrolls on that
/// axis. Its image covers what it paints (a shadow too), and it stops where its own edge, not its
/// shadow's, meets the box's. It keeps its place among the scrolling layers, as in the player: the
/// ones above it in the frame follow it as one image over the content, with their links.
fn sticky_html(s: &mut String, layers: &[Pinned], area: Rect, (vw, vh): (f64, f64)) {
    let (w, h) = (area.width(), area.height());
    let (sx, sy) = (w > vw, h > vh);
    for p in layers.iter().filter(|p| p.at == ScrollPosition::Sticky) {
        let (b, pt) = (p.bounds, p.paint);
        let (x, y) = (pt.x0 - area.x0, pt.y0 - area.y0);
        let room_w = if sx { (w - x).max(pt.width()) } else { pt.width() };
        let _ = write!(
            s,
            "<div class=\"k\" style=\"left:{}%;top:{}%;{};{}\"><div style=\"{}{}width:{}%;aspect-ratio:{:.2}/{:.2}\">{}{}</div></div>",
            num(pct(x, w)),
            num(pct(y, h)),
            if sx { "right:0".to_string() } else { format!("width:{}%", num(pct(pt.width(), w))) },
            if sy { "bottom:0".to_string() } else { format!("height:{}%", num(pct(pt.height(), h))) },
            if sy && b.y0 >= area.y0 { format!("top:{}%;", num(pct(pt.y0 - b.y0, vh))) } else { String::new() },
            if sx && b.x0 >= area.x0 { format!("left:{}%;", num(pct(pt.x0 - b.x0, vw))) } else { String::new() },
            num(pct(pt.width(), room_w)),
            pt.width(),
            pt.height(),
            p.img,
            p.links
        );
        if !p.above_img.is_empty() {
            s.push_str(&p.above_img);
            s.push_str(&p.above_links);
        }
    }
}

/// Where the link of hotspot `node` in scrolling `frame` goes, by the frame's child it is in.
fn holder_of(doc: &Document, frame: NodeId, node: NodeId, layers: &[Pinned]) -> Holder {
    let Some(child) = std::iter::once(node).chain(doc.ancestors(node)).find(|a| doc.node(*a).and_then(|n| n.parent) == Some(frame)) else {
        return Holder::Content;
    };
    for (o, p) in layers.iter().enumerate() {
        if p.layer == child {
            return Holder::Layer(o);
        }
        if p.above.contains(&child) {
            return Holder::Above(o);
        }
    }
    Holder::Content
}

/// The fixed `layers` of a screen whose content fills `area` and scrolls in a box of `view`, the
/// frame's `own` size before it grew to its content, written into the box after the content.
/// Fixed layers stay put on the screen while the content scrolls under them, and draw above it
/// (and above sticky layers), as in the player: they follow their constraints to the edges of the
/// part of the frame the screen shows.
///
/// They hang from an empty sticky line (`.f`) held to the bottom-left of the part of the box the
/// content shows in, so the browser's scrollbars stay clear and visible, and they move with the box
/// in a transition. `--u`, one page unit, is the content's own scale (the box's room across, or
/// down for content that scrolls only sideways, as the content is sized; `cqw` and `cqh` are that
/// room), so they line up with the content even where a scrollbar takes some of the box. A layer
/// keeps to the edge its constraint names: its distance from that edge is in page units.
fn fixed_html(s: &mut String, layers: &[Pinned], area: Rect, (vw, vh): (f64, f64), own: (f64, f64)) {
    let fixed: Vec<&Pinned> = layers.iter().filter(|p| p.at == ScrollPosition::Fixed).collect();
    if fixed.is_empty() {
        return;
    }
    let unit = if area.height() > vh { format!("100cqw/{}", num(vw)) } else { format!("100cqh/{}", num(vh)) };
    let _ = write!(s, "<div class=\"f\" style=\"--u:calc({unit})\">");
    let (dw, dh) = (vw - own.0, vh - own.1);
    let u = |v: f64| format!("var(--u)*{}", num(v));
    for p in fixed {
        let b = p.paint;
        let (pw, ph) = (b.width(), b.height());
        let (x, y) = (b.x0 - area.x0, b.y0 - area.y0);
        let left = match p.constraints.horizontal {
            HConstraint::Right => format!("right:calc({})", u(vw - (x + dw) - pw)),
            HConstraint::Center => format!("left:calc(50% + {})", u(x + dw / 2.0 - vw / 2.0)),
            _ => format!("left:calc({})", u(x)),
        };
        // From the line at the bottom of the box.
        let top = match p.constraints.vertical {
            VConstraint::Bottom => format!("top:calc({})", u(y + dh - vh)),
            VConstraint::Center => format!("top:calc({} - 50cqh)", u(y + dh / 2.0 - vh / 2.0)),
            _ => format!("top:calc({} - 100cqh)", u(y)),
        };
        let _ = write!(s, "<div style=\"{left};{top};width:calc({});height:calc({})\">{}{}</div>", u(pw), u(ph), p.img, p.links);
    }
    s.push_str("</div>");
}

/// The start of the `<a` tag that holds the links hotspot `node` makes, up to its place and the
/// closing `></a>`; None when it makes none.
fn link_tag(
    doc: &Document,
    node: NodeId,
    index: &HashMap<NodeId, usize>,
    groups: &HashMap<NodeId, usize>,
    motions: &mut Vec<(String, String)>,
    left_out: &mut BTreeSet<String>,
) -> Result<Option<String>> {
    let links = links_of(doc, node, index, left_out);
    if links.is_empty() {
        return Ok(None);
    }
    let mut attrs = String::new();
    for (on, link) in &links {
        let name = on.attr();
        let _ = match (on, link) {
            // A click is a link, with its transition classes.
            (On::Click, link) => write!(attrs, " {}", link_attrs(link, groups, motions)),
            (_, Link::Screen(j, ..)) => write!(attrs, " data-{name}=\"#s{j}\""),
            (_, Link::Back) => write!(attrs, " data-{name}=\"back\""),
            (_, Link::Url { url, new_tab }) => {
                write!(attrs, " data-{name}=\"{}\"{}", attr_escape(url), if *new_tab { format!(" data-{name}-blank") } else { String::new() })
            }
        };
        // A pointer link's transition and its reverse: `data-enter-t` and so on. While hovering
        // shows at once.
        if let Link::Screen(_, (tr, ms, easing), section) = *link
            && *on != On::Click
        {
            if matches!(on, On::Enter | On::Leave) {
                for (attr, tr) in [("t", tr), ("r", tr.reversed())] {
                    if tr != Transition::Instant {
                        let _ = write!(attrs, " data-{name}-{attr}=\"{}\"", motion_class(motions, tr, ms, easing));
                    }
                }
            }
            // The section it goes to, as a click's `data-g`.
            if let Some(g) = section.and_then(|g| groups.get(&g)) {
                let _ = write!(attrs, " data-{name}-g=\"{g}\"");
            }
        }
    }
    Ok(Some(format!("<a{attrs} aria-label=\"{}\"", attr_escape(&doc.get(node)?.name))))
}

/// The `href` (and `target`) attributes of a link, and a screen link's transition classes forward
/// (`data-t`) and back (`data-r`), and the number of the section a link to a section goes to
/// (`data-g`, see the script).
fn link_attrs(link: &Link, groups: &HashMap<NodeId, usize>, motions: &mut Vec<(String, String)>) -> String {
    let mut attrs = match link {
        Link::Screen(j, ..) => format!("href=\"#s{j}\""),
        // Only entries the page's own links made (see the script) go back to another screen.
        Link::Back => "href=\"javascript:if(history.state)history.back()\"".into(),
        Link::Url { url, new_tab: true } => format!("href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"", attr_escape(url)),
        Link::Url { url, new_tab: false } => format!("href=\"{}\"", attr_escape(url)),
    };
    if let Link::Screen(_, (tr, ms, easing), section) = *link {
        for (attr, tr) in [("t", tr), ("r", tr.reversed())] {
            if tr != Transition::Instant {
                let _ = write!(attrs, " data-{attr}=\"{}\"", motion_class(motions, tr, ms, easing));
            }
        }
        if let Some(g) = section.and_then(|g| groups.get(&g)) {
            let _ = write!(attrs, " data-g=\"{g}\"");
        }
    }
    attrs
}

/// The part of top-level `frame` a screen shows and the content it scrolls through, `(view,
/// content)` in page units, as the player has it: with a `device`, a frame bigger than its screen
/// scrolls through its whole size whatever its overflow; content past the frame's own edges
/// scrolls on the axes its overflow allows. Fixed layers take no room. None when nothing scrolls.
fn scroll_area(doc: &Document, frame: NodeId, device: Option<&Device>) -> Option<((f64, f64), (f64, f64))> {
    let n = doc.node(frame)?;
    if n.overflow == Overflow::None && device.is_none() {
        return None;
    }
    let (mut x1, mut y1) = (0.0f64, 0.0f64);
    for c in n.children.iter().filter_map(|c| doc.node(*c)) {
        if c.visible && c.scroll_position != ScrollPosition::Fixed {
            let b = figcraft_geom::transform_rect_bbox(c.transform, c.local_rect());
            (x1, y1) = (x1.max(b.x1), y1.max(b.y1));
        }
    }
    if let Some(l) = &n.layout {
        x1 += l.padding[1];
        y1 += l.padding[2];
    }
    let fin = |v: f64| if v.is_finite() { v } else { 0.0 };
    let x1 = if matches!(n.overflow, Overflow::Horizontal | Overflow::Both) { fin(x1) } else { 0.0 };
    let y1 = if matches!(n.overflow, Overflow::Vertical | Overflow::Both) { fin(y1) } else { 0.0 };
    let content = (x1.max(n.width), y1.max(n.height));
    let view = device.map_or((n.width, n.height), |d| (n.width.min(d.width), n.height.min(d.height)));
    (view.0 > 0.0 && view.1 > 0.0 && (content.0 > view.0 || content.1 > view.1)).then_some((view, content))
}

/// The links a hotspot makes, at most one per trigger: for each of click (or mouse down / up),
/// mouse enter, mouse leave and while hovering, its first interaction's first navigate, back or
/// open link action (while hovering: navigate only). What the page can't play goes into
/// `left_out`; After delay is `delayed_links`'.
fn links_of(doc: &Document, node: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Vec<(On, Link)> {
    let mut links: Vec<(On, Link)> = Vec::new();
    let Some(n) = doc.node(node) else { return links };
    for it in &n.interactions {
        if matches!(it.trigger, Trigger::AfterDelay { .. }) {
            continue;
        }
        let Some(on) = On::of(&it.trigger) else {
            left_out.insert(format!("\u{201c}{}\u{201d} interactions", trigger_kind(&it.trigger)));
            continue;
        };
        if it.delay_secs() > 0.0 {
            left_out.insert("delays (links act at once)".into());
        }
        for a in &it.actions {
            let found = match a {
                Action::Back | Action::OpenUrl { .. } if on == On::Hover => {
                    left_out.insert("back and open link while hovering (it shows a frame)".into());
                    None
                }
                // While hovering shows its frame at once.
                Action::Navigate { .. } if on == On::Hover => {
                    if it.transition != Transition::Instant {
                        left_out.insert("transitions while hovering (its frame shows at once)".into());
                    }
                    action_link(doc, &Interaction { transition: Transition::Instant, ..it.clone() }, a, index, left_out)
                }
                Action::OpenUrl { url, new_tab: true } if is_web_link(url) && on != On::Click => {
                    left_out.insert(
                        "new tabs from mouse enter or leave (where browsers block them as pop-ups, the link opens in the prototype's tab)".into(),
                    );
                    action_link(doc, it, a, index, left_out)
                }
                _ => action_link(doc, it, a, index, left_out),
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

/// The After delay interactions in `frame`, on it or any layer in it (the player times them all
/// from when the screen shows): each one's delay in milliseconds and its first navigate, back or
/// open link action.
fn delayed_links(doc: &Document, frame: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Vec<(u32, Link)> {
    let mut out = Vec::new();
    for node in doc.subtree(frame) {
        let Some(n) = doc.node(node) else { continue };
        for it in &n.interactions {
            let Trigger::AfterDelay { ms } = it.trigger else { continue };
            // A delay changes screens instantly.
            if it.transition != Transition::Instant {
                left_out.insert("transitions after a delay (screens change instantly)".into());
            }
            let it = &Interaction { transition: Transition::Instant, ..it.clone() };
            let mut link = None;
            for a in &it.actions {
                match (&link, action_link(doc, it, a, index, left_out)) {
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

/// The link one action of interaction `it` makes, a screen link with the interaction's transition;
/// what the page can't play goes into `left_out`.
fn action_link(doc: &Document, it: &Interaction, a: &Action, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Option<Link> {
    match a {
        Action::Navigate { dest, .. } => {
            let section = doc.node(*dest).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. })).then_some(*dest);
            match crate::proto_run::navigate_target(doc, *dest, &HashMap::new()).and_then(|f| index.get(&f)) {
                Some(j) => {
                    let tr = if it.transition == Transition::SmartAnimate {
                        left_out.insert("smart animate (plays as dissolve)".into());
                        Transition::Dissolve
                    } else {
                        it.transition
                    };
                    Some(Link::Screen(*j, (tr, it.duration_ms, it.easing), section))
                }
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
    let mut css = format!("{t}:not(.from) .in .m,{t}:not(.from) .out .m{{");
    if curve.starts_with("linear(") {
        // Browsers without `linear()` drop the declaration after this one and keep this.
        let _ = write!(css, "transition:transform {secs}s ease-out,opacity {secs}s ease-out;");
    }
    let _ = write!(css, "transition:transform {secs}s {curve},opacity {secs}s {curve}}}");
    let _ = write!(css, "{t}.from .in .m{{transform:{}{}}}", translate(to), if fade { ";opacity:0" } else { "" });
    if from != (0.0, 0.0) {
        let _ = write!(css, "{t} .out .m{{transform:{}}}{t}.from .out .m{{transform:none}}", translate(from));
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
        Trigger::KeyRelease { .. } => "Key/Gamepad release",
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
