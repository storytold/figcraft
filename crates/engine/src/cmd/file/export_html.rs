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
//! place, without a history entry. On drag follows its link once a press on its layer moves past a
//! few pixels (the way its transition goes, if it has one); while pressing shows its screen until
//! the press ends, as while hovering does, mouse, touch or pen alike. A trigger whose actions set
//! variables, set a variable mode or branch on a condition runs them in the page's script, its
//! links included.
//! Key/gamepad interactions play while their screen is shown: a key (or combination) the page
//! hears, or a controller button read through the browser's Gamepad API, follows the link of the
//! first layer of the screen that names it, as a click on it would (those with a hold time are
//! left out).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use figcraft_doc::proto::{
    Action, Device, Direction, Easing, Expr, GAMEPAD_BUTTONS, Interaction, KeyMods, MAX_ACTION_DEPTH, MAX_EXPR_DEPTH, Overflow, ScrollPosition,
    Transition, Trigger, key_alias,
};
use figcraft_doc::{Constraints, HConstraint, VConstraint, VariableType, VariableValue};
use figcraft_geom::Rect;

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
    "const under=()=>document.querySelector('.s:target')||document.querySelector('.start'),shown=()=>h&&h.s||under();",
    "const last={},seen=t=>{const s=t?.dataset?.g;if(s)for(const d of s.split(' '))last[d]=t.id};",
    "let h=null,inside=[],st=history.state||{i:0},cur=shown(),end,tm=[],g=0,on,q=0;seen(cur);",
    "const stop=()=>{tm.forEach(clearTimeout);tm=[];g++;on=null};",
    "const fire=a=>{if(h&&h.s)unhover();if(a.dataset.run){q=1;if(!run(+a.dataset.run))q=0;return}if(!a.target){q=a.href.startsWith('javascript:')&&!!history.state;return a.click()}",
    "const w=open(a.href,'_blank');if(w)w.opener=null;else{a.hidden=false;a.className='late'}};",
    "const arm=()=>{stop();document.querySelectorAll('.late').forEach(a=>{a.hidden=true;a.className=''});on=location.hash;const s=under(),k=g;",
    "s.querySelectorAll('a[data-after]').forEach(a=>{const at=performance.now()+ +a.dataset.after;",
    "const w=()=>{if(k!==g||under()!==s)return;const r=at-performance.now();if(r>0)tm.push(setTimeout(w,Math.min(r,2e9)));else fire(a)};",
    "tm.push(setTimeout(w,Math.min(+a.dataset.after,2e9)))})};",
    "const go=(t,nt,m)=>{if(t==='back'){if(h&&h.s)unhover();else if(!history.state)return;else{stop();history.back()}}",
    "else if(t[0]==='#'){if(m.g&&last[m.g])t='#'+last[m.g];if(h&&h.s&&t==='#'+under().id)unhover();",
    "else if(t!==location.hash){inside=[];location.hash=t;history.replaceState({i:st.i+1,t:m.t,r:m.r},'');arm()}else return}",
    // Without a click a browser may block the new tab as a pop-up: then the link opens here.
    "else{const w=nt&&open(t,'_blank');if(w)w.opener=null;else location.href=t}return 1};",
    "const act=(a,k)=>{const d=a.dataset;return d[k+'Run']?run(+d[k+'Run']):d[k]&&go(d[k],k+'Blank'in d,{t:d[k+'T'],r:d[k+'R'],g:d[k+'G']})};",
    // Back is the only `javascript:` link.
    // A press that moved, or that showed a screen while it lasted, is no click (`nc`): only the
    // viewer's own click is dropped, never one the script makes (a delay's link).
    "document.addEventListener('click',e=>{if(nc&&e.isTrusted){nc=0;e.preventDefault();return}const a=e.target.closest('a');if(!a||a.target)return;const d=a.dataset;if(d.run||d.downRun||d.upRun){e.preventDefault();press(d,e);return}",
    "const back=a.href.startsWith('javascript:');if(back||a.matches('[href^=\"#s\"]')){e.preventDefault();go(back?'back':a.hash,0,a.dataset)}});",
    // Only the pointer leaving puts a hover's variables back: a screen change ends the hover and
    // keeps them, as the player does.
    "const unhover=left=>{if(h){const a=h.a;if(h.v&&left)rs(h.v);if(h.s){h.s.classList.remove('hov');b.classList.remove('h')}h=null;inside=[];",
    "return left&&act(a,'leave')}};",
    // A hotspot counts only where it shows: inside the box its screen scrolls in, if it has one.
    "const clip=(r,v)=>({left:Math.max(r.left,v.left),top:Math.max(r.top,v.top),right:Math.min(r.right,v.right),bottom:Math.min(r.bottom,v.bottom)});",
    // The hotspots of screen `sh` (scrolling in box `v`) under a point, top-most first.
    "const at=(x,y,sh=shown(),v=(sh.querySelector('.v')||sh).getBoundingClientRect())=>x==null?[]:[...sh.querySelectorAll('a:not([data-after])')]",
    ".filter(a=>{const r=clip(a.getBoundingClientRect(),v);return x>=r.left&&x<r.right&&y>=r.top&&y<r.bottom}).reverse();",
    // While pressing holds its screen wherever the pointer goes.
    "let px,py;const track=(x,y)=>{if(end)return;px=x;py=y;if(h&&h.p)return;if(h&&!(x>=h.r.left&&x<h.r.right&&y>=h.r.top&&y<h.r.bottom)&&unhover(1))return;",
    "const sh=shown(),v=(sh.querySelector('.v')||sh).getBoundingClientRect(),hits=at(x,y,sh,v);",
    "const left=inside.filter(a=>!hits.includes(a)),entered=hits.filter(a=>!inside.includes(a));inside=hits;",
    "for(const a of left)if(act(a,'leave'))return;for(const a of entered)if(act(a,'enter'))return;",
    // A hover to a section shows the screen shown last in it; the screen it shows counts as shown.
    // A hover that runs actions (`data-hover-run`) shows the screen of the first screen link it
    // takes, and its variables go back when it ends. One that changes variables without showing
    // a screen is a hover too (no `s`): they stay changed until the pointer leaves its place.
    "const top=hits.find(a=>a.dataset.hover||a.dataset.hoverRun);let d=top&&!h&&entered.includes(top)&&top.dataset,sv=null;",
    "if(d&&d.hoverRun){sv=snap();const o=run(+d.hoverRun,1);d=o?{hover:o.go,hoverG:o.g}:{}}",
    "const to=d&&d.hover&&(d.hoverG&&last[d.hoverG]?'#'+last[d.hoverG]:d.hover);",
    "const s=to&&to!=='#'+under().id&&document.querySelector(to);",
    "if(s){h={a:top,r:clip(top.getBoundingClientRect(),v),s,v:sv};seen(s);s.classList.add('hov');b.classList.add('h');inside=[]}",
    "else if(sv&&rd)h={a:top,r:clip(top.getBoundingClientRect(),v),s:null,v:sv};else if(sv)rs(sv)};",
    "document.addEventListener('pointermove',e=>{if(e.pointerType!=='touch')track(e.clientX,e.clientY)});",
    // Scrolling moves hotspots under a pointer that stays still.
    "document.addEventListener('scroll',()=>{if(px!=null)track(px,py)},true);",
    "document.documentElement.addEventListener('pointerleave',e=>{if(e.pointerType!=='touch')track()});",
    // A press under way drags none of the hotspots of the screen it began on once that is gone.
    "addEventListener('hashchange',()=>{if(pt)pt.d=[];const f=h&&h.s||cur;unhover();inside=[];",
    "const n=history.state||{i:0},t=shown(),k=q?null:n.i>st.i?n.t:n.i<st.i?st.r:null;q=0;st=n;cur=t;seen(t);if(end)end();if(k!=null&&f&&t&&f!==t&&!R.matches)play(f,t,'t'+k);",
    "if(location.hash!==on)arm()});",
    // A press with the mouse's main button, a finger or a pen (`pt`: its pointer, where it went
    // down, the on drag hotspots under it). Once it moves more than 6 px it is a drag: the first
    // of those whose transition goes the drag's way (`data-drag-d`: mostly left, right, up or
    // down; none: any way) follows its `data-drag` link, as the player's on drag does. The
    // top-most while pressing hotspot under it shows its `data-press` screen as a hover screen
    // (`p`), whatever the pointer does, until the press ends; then the screen it came from shows
    // again with the variables as they were. While it shows, the page holds the pointer
    // (`setPointerCapture`), so its release reaches the page even outside the window, and losing
    // the pointer ends the press; only such a press is held, as the click after it is dropped
    // anyway and other presses keep their click's target. A press also ends when the window loses
    // the focus, or when the mouse comes back with its button already up.
    // A finger on an on drag hotspot doesn't scroll the page the way a drag there goes (another
    // way it still scrolls, and the press ends with it), and a link or image under the press
    // isn't dragged out of it.
    "let pt=null,nc=0;const way=(w,x,y)=>!w||(w==='l'?x<0&&-x>=Math.abs(y):w==='r'?x>0&&x>=Math.abs(y):w==='t'?y<0&&-y>=Math.abs(x):y>0&&y>=Math.abs(x));",
    "document.addEventListener('pointerdown',e=>{if(e.button)return;if(pt){if(pt.id!==e.pointerId)return;lift(pt)}nc=0;const hs=end?[]:at(e.clientX,e.clientY);",
    "pt={id:e.pointerId,x:e.clientX,y:e.clientY,d:hs.filter(a=>a.dataset.drag||a.dataset.dragRun)};const a=!h&&hs.find(a=>a.dataset.press||a.dataset.pressRun);if(!a)return;",
    "let d=a.dataset,sv=null;if(d.pressRun){sv=snap();const o=run(+d.pressRun,1);d=o?{press:o.go,pressG:o.g}:{}}",
    "const to=d.press&&(d.pressG&&last[d.pressG]?'#'+last[d.pressG]:d.press),s=to&&to!=='#'+under().id&&document.querySelector(to);",
    "if(s){h={a,p:1,s,v:sv};seen(s);s.classList.add('hov');b.classList.add('h');inside=[]}else if(sv&&rd)h={a,p:1,s:null,v:sv};else if(sv)rs(sv);",
    "if(h&&h.p)try{document.documentElement.setPointerCapture(e.pointerId)}catch(x){}});",
    "document.addEventListener('pointermove',e=>{if(!pt||e.pointerId!==pt.id)return;if(e.pointerType==='mouse'&&!(e.buttons&1))return lift(e);if(pt.m)return;",
    "const x=e.clientX-pt.x,y=e.clientY-pt.y;if(Math.hypot(x,y)<=6)return;pt.m=nc=1;const a=!end&&pt.d.find(a=>way(a.dataset.dragD,x,y));if(a)act(a,'drag')});",
    "const lift=e=>{if(!pt||e.id!==pt.id&&e.pointerId!==pt.id)return;pt=null;if(h&&h.p){const v=h.v;unhover();if(v)rs(v);nc=1}if(nc)setTimeout(()=>nc=0,0)};",
    "document.addEventListener('pointerup',lift);document.addEventListener('pointercancel',lift);addEventListener('blur',()=>{if(pt)lift(pt)});",
    "document.documentElement.addEventListener('lostpointercapture',lift);",
    "document.addEventListener('touchmove',e=>{const t=e.touches[0];if(!pt||!t)return;const x=t.clientX-pt.x,y=t.clientY-pt.y;",
    "if(h&&h.p||pt.d.some(a=>way(a.dataset.dragD,x,y)))e.preventDefault()},{passive:false});",
    "document.addEventListener('dragstart',e=>{if(pt)e.preventDefault()});document.addEventListener('contextmenu',e=>{if(h&&h.p)e.preventDefault()});",
    "addEventListener('pagehide',stop);addEventListener('pageshow',e=>{if(e.persisted){q=0;arm()}});arm();",
    "function play(f,t,c){f.classList.add('out');t.classList.add('in');b.classList.add(c,'from');",
    "const a=t.getBoundingClientRect(),o=f.getBoundingClientRect();f.style.setProperty('--clip',`inset(${a.top-o.top}px ${o.right-a.right}px ${o.bottom-a.bottom}px ${a.left-o.left}px)`);",
    "b.offsetWidth;b.classList.remove('from');",
    "const s=parseFloat(getComputedStyle(t.querySelector('.m')).transitionDuration)||0,w=setTimeout(end=()=>{clearTimeout(w);end=null;f.style.removeProperty('--clip');f.classList.remove('out');t.classList.remove('in');b.classList.remove(c)},s*1000+50)}"
);

/// Variables and conditionals (`run`), as the player runs them: a hotspot's `data-run` (a click),
/// `data-down-run` and `data-up-run` (its mouse down and mouse up), `data-enter-run`,
/// `data-leave-run` and `data-hover-run`, and a delay's `data-run`, name a program of `P`, whose
/// `a` lists its actions in order: `set` a variable to a value `v` or expression `e`, `mode` (a
/// collection and the mode it switches to), `if` (blocks of a condition, or null for else, and their
/// actions) and `go` (a link as `go` takes it, with its `t`, `r`, `g` and `nt`). Of its links, the
/// first that does something acts. `V` holds the variables the programs read and set: collection
/// `c`, type `k` and the value per mode `v` (`{a}` an alias, null a colour); setting one sets it in
/// every mode. `C` holds collections: default mode `d` and modes `n` (id, name). `M` holds the modes
/// set variable mode chose; a program's layer reads a collection in the mode chosen inside its
/// top-level frame (`f`), else in `M`, else in the mode its frame or page chose (`b`). Expressions
/// (`v` a literal, `r` a variable, `mo` a collection's mode name, `im` a variable in a mode, `o` and
/// `a` an operator and its arguments) evaluate as `proto.evaluate` does: undefined is no value.
const VAR_SCRIPT: &str = concat!(
    "const M={},md=(p,c)=>p.f[c]??M[c]??p.b[c];",
    "const rv=(id,mo,n)=>{const v=V[id],c=v&&C[v.c];if(!c||c.d==null||n>32)return;const m=mo(v.c);",
    "const e=v.v.find(x=>x[0]===m)||v.v.find(x=>x[0]===c.d)||v.v[0];if(!e||e[1]===null)return;",
    "return typeof e[1]==='object'?rv(e[1].a,mo,n+1):e[1]};",
    // Numbers as text as the presenter writes them: big ones in full, never with an exponent.
    "const big=x=>{const[m,e]=String(Math.abs(x)).split('e+');if(!e)return''+x;const[i,f='']=m.split('.');return(x<0?'-':'')+i+f+'0'.repeat(e-f.length)};",
    "const tx=x=>typeof x==='string'?x:typeof x==='boolean'?''+x:typeof x!=='number'?undefined:",
    "Math.abs(x)>=9e18?big(x):''+Math.sign(x)*Math.round(Math.abs(x)*100)/100;",
    // Text compares by code points, as `proto.evaluate` does (not by UTF-16 units).
    "const cp=(x,y)=>{const a=[...x],b=[...y],n=Math.min(a.length,b.length);for(let i=0;i<n;i++){const d=a[i].codePointAt(0)-b[i].codePointAt(0);if(d)return d}return a.length-b.length};",
    "const sm=(x,y)=>typeof x==='number'&&typeof y==='number'?Math.abs(x-y)<=1e-9*Math.max(Math.abs(x),Math.abs(y),1):x===y;",
    "const ap=(o,a)=>{const N=a.every(x=>typeof x==='number'),B=a.every(x=>typeof x==='boolean');",
    "const fold=f=>{if(!N||!a.length)return;let r=a[0];for(let i=1;i<a.length;i++){r=f(r,a[i]);if(r===undefined)return}return isFinite(r)?r:undefined};",
    "switch(o){case'add':if(a.some(x=>typeof x==='string')){let s='',n=0;for(const x of a){const t=tx(x);if(t===undefined)return;",
    "if(n<1e4){const c=Array.from(t).slice(0,1e4-n);s+=c.join('');n+=c.length}}return s}return fold((x,y)=>x+y);",
    "case'subtract':return fold((x,y)=>x-y);case'multiply':return fold((x,y)=>x*y);case'divide':return fold((x,y)=>y!==0?x/y:undefined);",
    "case'equals':case'notEqual':{if(a.length<2)return;const q=a.slice(1).every(x=>sm(a[0],x));return o==='equals'?q:!q}",
    "case'less':case'lessOrEqual':case'greater':case'greaterOrEqual':{if(a.length!==2)return;const[x,y]=a;",
    "if(!(typeof x==='number'&&typeof y==='number'||typeof x==='string'&&typeof y==='string'))return;const c=typeof x==='number'?(x<y?-1:x>y?1:0):cp(x,y);",
    "return o==='less'?c<0:o==='lessOrEqual'?c<=0:o==='greater'?c>0:c>=0}",
    "case'and':return B&&a.length?a.every(x=>x):undefined;case'or':return B&&a.length?a.some(x=>x):undefined;",
    "case'not':return a.length===1&&typeof a[0]==='boolean'?!a[0]:undefined;",
    "case'negate':return a.length!==1?undefined:typeof a[0]==='number'?-a[0]:typeof a[0]==='boolean'?!a[0]:undefined}};",
    "const ev=(e,p,d)=>{if(!e||d>32)return;const mo=c=>md(p,c);if('v'in e)return e.v??undefined;if('r'in e)return rv(e.r,mo,0);",
    "if('mo'in e){const c=C[e.mo];return c&&c.n.length?(c.n.find(x=>x[0]===mo(e.mo))||c.n[0])[1]:undefined}",
    "if('im'in e){const v=V[e.im[0]],c=v&&C[v.c];if(!c||!c.n.some(x=>x[0]===e.im[1]))return;return rv(e.im[0],k=>k===v.c?e.im[1]:mo(k),0)}",
    // As in `proto.evaluate`, one operation's text operands hold at most 1 MiB of UTF-8 together.
    "const a=[];let n=0;for(const x of e.a||[]){const y=ev(x,p,d+1);if(y===undefined)return;",
    "if(typeof y==='string'){for(const c of y){const u=c.codePointAt(0);n+=u<128?1:u<2048?2:u<65536?3:4}if(n>1048576)return}a.push(y)}return ap(e.o,a)};",
    // A set variable's value fits its type: numbers and booleans become text for a string variable.
    "const setv=(o,p)=>{const v=V[o.set];if(!v)return;let x='e'in o?ev(o.e,p,0):o.v;if(x==null)return;",
    "if(v.k==='string')x=tx(x);if(typeof x!==v.k)return;for(const e of v.v)e[1]=x;return 1};",
    // While hovering puts the variables back as they were when the pointer leaves (`snap`, `rs`).
    "const snap=()=>JSON.stringify([V,M]),rs=s=>{const[a,m]=JSON.parse(s);Object.assign(V,a);for(const k in M)delete M[k];Object.assign(M,m)};",
    // `run` returns the link that acted and leaves in `rd` whether the steps did anything, as the
    // player's actions say. While hovering (`hv`), the first screen link is the screen to show.
    "let rd=0;const run=(k,hv)=>{const p=P[k];let done=0;rd=0;if(!p)return 0;const x=ops=>{let did=0;for(const o of ops)",
    "if('go'in o){if(!done&&(hv?o.go[0]==='#'&&(done=o):go(o.go,o.nt,o)&&(done=1)))did=1}",
    "else if('set'in o){if(setv(o,p))did=1}else if(o.mode){M[o.mode[0]]=o.mode[1];did=1}",
    "else if(o.if){const b=o.if.find(b=>b[0]===null||ev(b[0],p,0)===true);if(b&&x(b[1]))did=1}return did};rd=x(p.a);return done};",
    // A press (`data-down-run`) runs on the pointer going down, a release (`data-up-run`) where
    // the pointer comes up after a press in the page; a release that did something, or a press
    // that left the screen, keeps the click that follows from running (`sk`). A click from the
    // keyboard runs the press and the release first.
    "let pd=0,sk=0;const pa=e=>{const a=e.target&&e.target.closest&&e.target.closest('a');return a&&a.dataset};",
    "document.addEventListener('pointerdown',e=>{if(e.button)return;pd=1;sk=0;const d=pa(e);if(d&&d.downRun&&run(+d.downRun))sk=1});",
    "document.addEventListener('pointerup',e=>{if(e.button||!pd)return;pd=0;const d=pa(e);if(d&&d.upRun){run(+d.upRun);if(rd)sk=1}});",
    "const press=(d,e)=>{if(!e.detail){sk=0;if(d.downRun&&run(+d.downRun))sk=1;else if(d.upRun){run(+d.upRun);if(rd)sk=1}}",
    "if(sk){sk=0;return}if(d.run)run(+d.run)};"
);

/// What set variable and set variable mode can't change in the page.
const BOUND: &str = "text, fills and other properties bound to variables (screens show their exported values)";
const COLOURS: &str = "colour variables and colours in expressions (they give no value in the page)";
const HOVER_LINKS: &str = "back and open link while hovering (it shows a frame)";
const HOVER_MOTION: &str = "transitions while hovering (its frame shows at once)";
const POINTER_TABS: &str = "new tabs from mouse enter or leave (where browsers block them as pop-ups, the link opens in the prototype's tab)";
const PRESS_LINKS: &str = "back and open link while pressing (it shows a frame)";
const PRESS_MOTION: &str = "transitions while pressing (its frame shows at once)";
const DRAG_TABS: &str = "new tabs from a drag (where browsers block them as pop-ups, the link opens in the prototype's tab)";

/// The trigger a hotspot's link answers to in the exported page.
#[derive(Clone, Copy, PartialEq)]
enum On {
    Click,
    Enter,
    Leave,
    Hover,
    Drag,
    Press,
}

impl On {
    fn of(t: &Trigger) -> Option<On> {
        match t {
            Trigger::OnClick | Trigger::MouseDown | Trigger::MouseUp => Some(On::Click),
            Trigger::MouseEnter => Some(On::Enter),
            Trigger::MouseLeave => Some(On::Leave),
            Trigger::OnHover => Some(On::Hover),
            Trigger::OnDrag => Some(On::Drag),
            Trigger::OnPress => Some(On::Press),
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
            On::Drag => "drag",
            On::Press => "press",
        }
    }

    fn name(self) -> &'static str {
        match self {
            On::Click => "a click",
            On::Enter => "a mouse enter",
            On::Leave => "a mouse leave",
            On::Hover => "a while hovering",
            On::Drag => "an on drag",
            On::Press => "a while pressing",
        }
    }

    /// While hovering and while pressing show a screen over the current one for as long as they
    /// last: navigate only, at once.
    fn shows(self) -> bool {
        matches!(self, On::Hover | On::Press)
    }

    /// What the page leaves out of a trigger that shows a screen: back and open link, and
    /// transitions.
    fn shown_left_out(self) -> (&'static str, &'static str) {
        if self == On::Press { (PRESS_LINKS, PRESS_MOTION) } else { (HOVER_LINKS, HOVER_MOTION) }
    }
}

/// Key/gamepad links: a key pressed (not held) with exactly the modifiers its trigger names clicks
/// the shown screen's hidden link for it (`data-key`, see [`key_of`]). Keys go by the character
/// typed (the keyboard's layout), and by their place (`KeyK`, `Digit1`, `BracketLeft` as `[`) only
/// when a modifier changed the character, so Shift+1 and Alt+K on a Mac still name 1 and K. Keys
/// without a character of their own (`Numpad1`, `LaunchApp1`) go by their place too. A modifier
/// key pressed by itself (`ShiftLeft`, `MetaLeft`) sets its own flag, which isn't one of its
/// modifiers. In a block of its own, so its names don't meet the variable script's.
const KEY_SCRIPT: &str = "{const C={BracketLeft:'[',BracketRight:']',Equal:'=',Minus:'-',Semicolon:';',Quote:\"'\",Comma:',',Period:'.',Slash:'/',Backslash:'\\\\',Backquote:'`'};\
addEventListener('keydown',e=>{if(e.repeat||e.isComposing)return;const o={Control:'ctrl',Alt:'alt',Shift:'shift',Meta:'cmd'}[e.key],f=(d,n)=>d&&n!==o?n+'+':'',\
m=f(e.ctrlKey,'ctrl')+f(e.altKey,'alt')+f(e.shiftKey,'shift')+f(e.metaKey,'cmd'),s=shown(),\
c=C[e.code]||e.code.replace(/^(Key|Digit)/,''),ks=[e.key===' '?'space':e.key];if(c===e.code||m&&!/^[a-z]$/i.test(e.key))ks.push(c);\
if(s)for(const k of ks){const a=s.querySelector(`a[data-key=\"${CSS.escape(m+k.toLowerCase())}\"]`);if(a){e.preventDefault();a.click();return}}})}";

/// Controller buttons, only in pages that use them: once a standard-mapped controller connects,
/// its buttons are read every frame; a button that goes down while the page has the focus clicks
/// the shown screen's link for it (one per frame; held buttons don't repeat). A slot without a
/// controller forgets its buttons, so a reconnected one's held button counts again. `G` names the
/// standard layout's buttons by index, as [`key_of`] does.
const PAD_SCRIPT: &str = "function pad(){const f=document.hasFocus(),gs=navigator.getGamepads?navigator.getGamepads():[];let hit=!1;P.length=gs.length;\
for(let j=0;j<gs.length;j++){const g=gs[j];if(!g||g.mapping!=='standard'){P[j]=0;continue}const w=P[j]||[];\
P[j]=g.buttons.map((x,i)=>{if(x.pressed&&!w[i]&&f&&!hit&&G[i]){const a=shown()?.querySelector(`a[data-key=\"${G[i]}\"]`);if(a){hit=!0;a.click()}}return x.pressed})}requestAnimationFrame(pad)}\
addEventListener('gamepadconnected',()=>{if(!pad.on){pad.on=1;pad()}});";

/// How a navigate link changes screens: its transition, duration (ms) and easing.
type Motion = (Transition, u32, Easing);

/// What one hotspot does in the exported page. A link to a screen keeps how it plays and the
/// section it goes to, if any (which may open another of that section's screens).
enum Link {
    Screen(usize, Motion, Option<NodeId>),
    Back,
    Url {
        url: String,
        new_tab: bool,
    },
    /// Program `P[k]` of the page's script: actions that set variables or branch (see `VAR_SCRIPT`).
    Run(usize),
    /// A click whose mouse down, mouse up or click sets variables or branches: the programs each
    /// runs, on the press, the release and the click.
    Press {
        down: Option<usize>,
        up: Option<usize>,
        click: Option<usize>,
    },
}

/// What the page leaves out of a new tab trigger `on` opens: the script opens it without a click,
/// which browsers may block as a pop-up. None for a click (and the triggers that open no links).
fn pointer_tabs(on: On) -> Option<&'static str> {
    match on {
        On::Enter | On::Leave => Some(POINTER_TABS),
        On::Drag => Some(DRAG_TABS),
        On::Click | On::Hover | On::Press => None,
    }
}

/// The programs of the page's script, and the variables and collections they read and set.
struct Programs<'a> {
    groups: &'a HashMap<NodeId, usize>,
    list: Vec<Value>,
    vars: BTreeSet<String>,
    colls: BTreeSet<String>,
}

/// Whether actions set variables or branch (only the page's script can run them).
fn has_vars(actions: &[Action]) -> bool {
    actions.iter().any(|a| matches!(a, Action::SetVariable { .. } | Action::SetVariableMode { .. } | Action::Conditional { .. }))
}

impl Programs<'_> {
    /// Add the program running the actions of interaction `it` on layer `node`, for trigger `on`
    /// (None: after a delay), and return its number and the most links one run of it meets.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        doc: &Document,
        node: NodeId,
        it: &Interaction,
        on: Option<On>,
        index: &HashMap<NodeId, usize>,
        motions: &mut Vec<(String, String)>,
        left_out: &mut BTreeSet<String>,
    ) -> (usize, usize) {
        let ops = self.ops(doc, it, &it.actions, on, index, motions, left_out, 0);
        let links = links_in(&ops);
        let (fixed, base) = mode_sources(doc, node);
        self.list.push(json!({"a": ops, "f": fixed, "b": base}));
        (self.list.len() - 1, links)
    }

    /// The program steps of `actions` (of interaction `it`), `depth` conditionals deep.
    #[allow(clippy::too_many_arguments)]
    fn ops(
        &mut self,
        doc: &Document,
        it: &Interaction,
        actions: &[Action],
        on: Option<On>,
        index: &HashMap<NodeId, usize>,
        motions: &mut Vec<(String, String)>,
        left_out: &mut BTreeSet<String>,
        depth: usize,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        for a in actions {
            match a {
                Action::SetVariable { variable, value, expr } => {
                    let Some(v) = doc.variables.get_by_id(variable) else { continue };
                    if v.kind == VariableType::Color {
                        left_out.insert(COLOURS.into());
                        continue;
                    }
                    let (id, kind) = (v.id.clone(), v.kind);
                    let step = match expr {
                        Some(e) => json!({"set": id, "e": self.expr(doc, e, left_out, 0)}),
                        None => match crate::proto_run::literal(kind, value) {
                            Some(l) => json!({"set": id, "v": plain(&l)}),
                            None => continue,
                        },
                    };
                    self.vars.insert(id);
                    left_out.insert(BOUND.into());
                    out.push(step);
                }
                Action::SetVariableMode { collection, mode } => {
                    let Some(c) = doc.variables.collection_by_id(collection).filter(|c| c.mode_by_id(mode).is_some()) else { continue };
                    self.colls.insert(c.id.clone());
                    left_out.insert(BOUND.into());
                    out.push(json!({"mode": [c.id, mode]}));
                }
                Action::Conditional { blocks } => {
                    if depth >= MAX_ACTION_DEPTH {
                        continue;
                    }
                    let mut list = Vec::new();
                    for b in blocks {
                        let cond = b.condition.as_ref().map(|c| self.expr(doc, c, left_out, 0));
                        list.push(json!([cond, self.ops(doc, it, &b.actions, on, index, motions, left_out, depth + 1)]));
                    }
                    out.push(json!({"if": list}));
                }
                Action::Back | Action::OpenUrl { .. } if on.is_some_and(On::shows) => {
                    left_out.insert(on.map_or(HOVER_LINKS, |o| o.shown_left_out().0).into());
                }
                // While hovering and while pressing show their frame at once.
                Action::Navigate { .. } if on.is_some_and(On::shows) => {
                    if it.transition != Transition::Instant {
                        left_out.insert(on.map_or(HOVER_MOTION, |o| o.shown_left_out().1).into());
                    }
                    if let Some(link) = action_link(doc, &Interaction { transition: Transition::Instant, ..it.clone() }, a, index, left_out) {
                        out.push(self.link_op(&link, motions));
                    }
                }
                _ => {
                    if let Some(tabs) = on.and_then(pointer_tabs)
                        && matches!(a, Action::OpenUrl { url, new_tab: true } if is_web_link(url))
                    {
                        left_out.insert(tabs.into());
                    }
                    if let Some(link) = action_link(doc, it, a, index, left_out) {
                        out.push(self.link_op(&link, motions));
                    }
                }
            }
        }
        out
    }

    /// A link as a `go` step, with what the script's `go` takes besides it.
    fn link_op(&self, link: &Link, motions: &mut Vec<(String, String)>) -> Value {
        match link {
            Link::Screen(j, (tr, ms, easing), section) => {
                let mut op = json!({"go": format!("#s{j}")});
                for (attr, tr) in [("t", *tr), ("r", tr.reversed())] {
                    if tr != Transition::Instant {
                        op[attr] = json!(motion_class(motions, tr, *ms, *easing).to_string());
                    }
                }
                if let Some(g) = section.and_then(|g| self.groups.get(&g)) {
                    op["g"] = json!(g.to_string());
                }
                op
            }
            Link::Back => json!({"go": "back"}),
            Link::Url { url, new_tab } => {
                let mut op = json!({"go": url});
                if *new_tab {
                    op["nt"] = json!(1);
                }
                op
            }
            Link::Run(_) | Link::Press { .. } => Value::Null,
        }
    }

    /// An expression as the script evaluates it, noting the variables and collections it reads.
    fn expr(&mut self, doc: &Document, e: &Expr, left_out: &mut BTreeSet<String>, depth: usize) -> Value {
        if depth > MAX_EXPR_DEPTH {
            return json!({"v": null});
        }
        match e {
            Expr::Value(VariableValue::Alias(id)) => {
                self.read(doc, id, left_out);
                json!({"r": id})
            }
            Expr::Value(v @ (VariableValue::Number(_) | VariableValue::String(_) | VariableValue::Boolean(_))) => json!({"v": plain(v)}),
            Expr::Value(_) => {
                left_out.insert(COLOURS.into());
                json!({"v": null})
            }
            Expr::Mode { collection } => {
                self.colls.insert(collection.clone());
                json!({"mo": collection})
            }
            Expr::InMode { variable, mode } => {
                self.read(doc, variable, left_out);
                json!({"im": [variable, mode]})
            }
            Expr::Op { op, args } => {
                let args: Vec<Value> = args.iter().map(|a| self.expr(doc, a, left_out, depth + 1)).collect();
                json!({"o": op, "a": args})
            }
        }
    }

    /// Note that an expression reads variable `id`.
    fn read(&mut self, doc: &Document, id: &str, left_out: &mut BTreeSet<String>) {
        if doc.variables.get_by_id(id).is_some_and(|v| v.kind == VariableType::Color) {
            left_out.insert(COLOURS.into());
        }
        self.vars.insert(id.to_string());
    }

    /// The script's data and what runs it: `P`, and `V` and `C` with every variable the programs
    /// reach through aliases. Empty without programs.
    fn script(&self, doc: &Document) -> String {
        if self.list.is_empty() {
            return String::new();
        }
        let vars = &doc.variables;
        let (mut todo, mut colls) = (self.vars.iter().cloned().collect::<Vec<_>>(), self.colls.clone());
        let mut out = serde_json::Map::new();
        while let Some(id) = todo.pop() {
            let Some(v) = vars.get_by_id(&id).filter(|_| !out.contains_key(&id)) else { continue };
            colls.insert(v.collection.clone());
            let values: Vec<Value> = v
                .values
                .iter()
                .map(|(m, x)| {
                    if let VariableValue::Alias(a) = x {
                        todo.push(a.clone());
                    }
                    json!([m, plain(x)])
                })
                .collect();
            let kind = match v.kind {
                VariableType::Number => "number",
                VariableType::String => "string",
                VariableType::Boolean => "boolean",
                VariableType::Color => "color",
                VariableType::Easing => "easing",
            };
            out.insert(id, json!({"c": v.collection, "k": kind, "v": values}));
        }
        let collections: serde_json::Map<String, Value> = colls
            .iter()
            .filter_map(|c| vars.collection_by_id(c))
            .map(|c| (c.id.clone(), json!({"d": c.default_mode(), "n": c.modes.iter().map(|m| json!([m.id, m.name])).collect::<Vec<_>>()})))
            .collect();
        format!(
            "const P={},V={},C={};{VAR_SCRIPT}",
            script_json(&Value::Array(self.list.clone())),
            script_json(&Value::Object(out)),
            script_json(&Value::Object(collections))
        )
    }
}

/// A value the script holds: numbers, text and booleans as they are, an alias as `{a}`, a colour
/// as null.
fn plain(v: &VariableValue) -> Value {
    match v {
        VariableValue::Number(n) if n.is_finite() => json!(n),
        VariableValue::String(s) => json!(s),
        VariableValue::Boolean(b) => json!(b),
        VariableValue::Alias(a) => json!({"a": a}),
        _ => Value::Null,
    }
}

/// JSON that is safe inside a `<script>`: no `</script>` or `<!--` in its text.
fn script_json(v: &Value) -> String {
    v.to_string().replace('<', "\\u003c").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

/// The most links one run of program steps `ops` meets: each link, and the most of any block of a
/// conditional.
fn links_in(ops: &[Value]) -> usize {
    ops.iter()
        .map(|o| match (o.get("go"), o.get("if").and_then(Value::as_array)) {
            (Some(_), _) => 1,
            (_, Some(blocks)) => blocks.iter().map(|b| b.get(1).and_then(Value::as_array).map_or(0, |a| links_in(a))).max().unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// The modes `node` reads variables in, as the player has them, `(fixed, base)`: those chosen
/// inside its top-level frame or by an instance's main component, which set variable mode doesn't
/// change, and those its top-level frame or its page chose, which it does.
fn mode_sources(doc: &Document, node: NodeId) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let page = doc.page_of(node);
    let mut chain = doc.ancestors(node);
    chain.reverse();
    chain.push(node);
    let mut out: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for a in chain {
        let Some(n) = doc.node(a) else { continue };
        if let NodeKind::Instance { component, .. } = &n.kind
            && let Some(main) = doc.node(*component)
        {
            out.extend(main.var_modes.iter().map(|(k, v)| (k.clone(), (v.clone(), false))));
        }
        let base = page.is_some() && (Some(a) == page || n.parent == page);
        out.extend(n.var_modes.iter().map(|(k, v)| (k.clone(), (v.clone(), base))));
    }
    let (base, fixed): (BTreeMap<_, _>, BTreeMap<_, _>) = out.into_iter().partition(|(_, (_, b))| *b);
    let strip = |m: BTreeMap<String, (String, bool)>| m.into_iter().map(|(k, (v, _))| (k, v)).collect();
    (strip(fixed), strip(base))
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

/// The children of `frame` in the order they paint, bottom first (First on top in auto layout
/// reverses it), each with the shown mask that clips it, if any.
fn paint_order(doc: &Document, frame: NodeId) -> Result<Vec<(NodeId, Option<NodeId>)>> {
    let n = doc.get(frame)?;
    let nodes: Vec<Option<&Node>> = n.children.iter().map(|c| doc.node(*c)).collect();
    let reverse = n.layout.as_ref().is_some_and(|l| l.reverse_z);
    let mut order = Vec::with_capacity(nodes.len());
    for run in Document::paint_runs_of(&nodes, reverse) {
        let mask = nodes.get(run.start).copied().flatten().filter(|m| m.is_mask && m.visible).map(|m| m.id);
        order.extend(n.children.get(run).unwrap_or(&[]).iter().map(|&c| (c, mask.filter(|m| *m != c))));
    }
    Ok(order)
}

/// Shows only the children of `frame` (`order`, see [`paint_order`]) that were visible (`shown`:
/// visible, and whether a mask shows itself) and that `keep` picks, with the masks that clip them:
/// a mask kept only for that clips without showing itself, so its own pixels don't show twice.
fn show_only(doc: &mut Document, order: &[(NodeId, Option<NodeId>)], shown: &[(NodeId, bool, bool)], keep: impl Fn(NodeId) -> bool) -> Result<()> {
    for &(c, vis, show_mask) in shown {
        let n = doc.get_mut(c)?;
        (n.visible, n.show_mask) = (vis && keep(c), show_mask);
    }
    for &(c, mask) in order {
        if let Some(m) = mask.filter(|m| !keep(*m))
            && doc.node(c).is_some_and(|n| n.visible)
        {
            let n = doc.get_mut(m)?;
            (n.visible, n.show_mask) = (true, false);
        }
    }
    Ok(())
}

/// `scale`, lowered so an image of what covers `area` stays within [`MAX_SIDE`]: a fixed layer
/// far wider than the screen, for one, which the content's size doesn't count.
fn layer_scale(scale: f64, area: Rect) -> f64 {
    scale.min(MAX_SIDE / area.width().max(area.height()))
}

/// A PNG of `frame` drawn in `area` of the page at `scale`, as [`encode_file`] draws it.
fn area_png(doc: &Document, frame: NodeId, area: Rect, scale: f64) -> Result<Vec<u8>> {
    let pix = figcraft_render::render_area_over(doc, &[frame], &super::export::backdrop_layers(doc, &[frame]), area, scale)
        .ok_or_else(|| EngineError::Other("render failed".into()))?;
    figcraft_render::encode_export_with(&pix, ExportFormat::Png, doc.color_profile, ExportSetting::DEFAULT_QUALITY).map_err(EngineError::Other)
}

/// The fixed and sticky layers of scrolling `frame` (its direct children, as in the player), each
/// drawn alone at `scale` (less for one too big for it; one a mask clips with that mask, where it
/// is at the start), and the images of the scrolling layers above each sticky one (the whole
/// frame's size, without its own fills, strokes and effects), in the order the frame paints them.
/// Leaves them all hidden in `doc`, so the frame's image is the content under every sticky layer
/// and nothing shows twice. Each image keeps the masks that clip its layers.
fn pin_layers(doc: &mut Document, frame: NodeId, scale: f64) -> Result<Vec<Pinned>> {
    let order = paint_order(doc, frame)?;
    // Without the bounding box, an image covers what the layer paints: its shadow too.
    let painted = ExportSetting { format: ExportFormat::Png, ..Default::default() };
    let png_img = |alt: &str, png: Vec<u8>, class: &str| {
        format!("<img{class} alt=\"{}\" src=\"data:image/png;base64,{}\">", attr_escape(alt), base64::engine::general_purpose::STANDARD.encode(png))
    };
    let mut layers: Vec<Pinned> = Vec::new();
    // The layers a mask clips, by their place in `layers`, with their names: drawn below, in the
    // frame with that mask.
    let mut masked: Vec<(usize, String)> = Vec::new();
    for &(c, mask) in &order {
        let Some(n) = doc.node(c).filter(|n| n.visible) else { continue };
        if n.scroll_position == ScrollPosition::Scrolls {
            if let Some(p) = layers.iter_mut().rev().find(|p| p.at == ScrollPosition::Sticky) {
                p.above.push(c);
            }
            continue;
        }
        let (at, constraints, name) = (n.scroll_position, n.constraints, n.name.clone());
        // A line has no height but paints its stroke: what the layer paints decides whether it
        // has an image; its geometry is where it sticks.
        let Some(bounds) = doc.world_bounds(c) else { continue };
        let Some(paint) = super::export::export_area(doc, &[c], &painted).filter(|b| b.width() > 0.0 && b.height() > 0.0) else { continue };
        let img = if mask.is_some() {
            masked.push((layers.len(), name));
            String::new()
        } else {
            png_img(&name, encode_file(doc, &[c], &painted, layer_scale(scale, paint))?.0, "")
        };
        let (links, above, above_img, above_links) = (String::new(), Vec::new(), String::new(), String::new());
        layers.push(Pinned { layer: c, at, bounds, paint, img, constraints, links, above, above_img, above_links });
    }
    // The frame without its own paint (under the content's image), with only some of its layers
    // showing: each masked layer in what it paints, and the scrolling layers above each sticky one.
    let whole = ExportSetting { format: ExportFormat::Png, include_bounding_box: true, ..Default::default() };
    let shown: Vec<(NodeId, bool, bool)> = order.iter().filter_map(|&(c, _)| doc.node(c).map(|n| (c, n.visible, n.show_mask))).collect();
    let n = doc.get_mut(frame)?;
    let own_paint = (std::mem::take(&mut n.fills), std::mem::take(&mut n.strokes), std::mem::take(&mut n.effects));
    for (k, name) in masked {
        let (c, paint) = (layers[k].layer, layers[k].paint);
        show_only(doc, &order, &shown, |x| x == c)?;
        layers[k].img = png_img(&name, area_png(doc, frame, paint, layer_scale(scale, paint))?, "");
    }
    for k in 0..layers.len() {
        if layers[k].above.is_empty() {
            continue;
        }
        show_only(doc, &order, &shown, |c| layers[k].above.contains(&c))?;
        layers[k].above_img = png_img("", encode_file(doc, &[frame], &whole, scale)?.0, " class=\"o\"");
    }
    // The content under every sticky layer.
    show_only(doc, &order, &shown, |c| !layers.iter().any(|p| p.layer == c || p.above.contains(&c)))?;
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
    let mut programs = Programs { groups: &groups, list: Vec::new(), vars: BTreeSet::new(), colls: BTreeSet::new() };
    // The keys some screen has a link for.
    let mut key_names: BTreeSet<String> = BTreeSet::new();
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
        // Screens look as on the canvas: fills hidden from exports still show.
        let (png, _) = encode_file(&doc, &[frame], &setting, scale)?;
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
            let Some(tag) = link_tag(&doc, node, &index, &groups, &mut programs, &mut motions, &mut left_out)? else { continue };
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
        for (ms, link) in delayed_links(&doc, frame, &index, &mut programs, &mut motions, &mut left_out) {
            let text = match &link {
                Link::Url { url, .. } => attr_escape(url),
                _ => String::new(),
            };
            let _ = write!(s, "<a hidden data-after=\"{ms}\" {}>{text}</a>", link_attrs(&link, &groups, &mut motions));
        }
        // Key/gamepad links, hidden: the script clicks them. As in the player, a key plays the
        // first interaction for it of the first layer of the screen that has one (hidden layers too).
        for (key, link) in key_links(&doc, frame, &index, &mut left_out) {
            let _ = write!(s, "<a {} hidden data-key=\"{}\"></a>", link_attrs(&link, &groups, &mut motions), attr_escape(&key));
            key_names.insert(key);
        }
        s.push_str("</section>");
        screens.push((i, s));
    }
    // The start screen goes last: it shows until a screen before it is the URL's target.
    screens.sort_by_key(|(i, _)| *i == start);
    let body: String = screens.into_iter().map(|(_, s)| s).collect();
    let motion_css: String = motions.into_iter().map(|(_, css)| css).collect();
    let var_script = programs.script(&doc);
    let script = nav_script(&key_names);
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>\
         html,body{{margin:0;height:100%}}body{{display:flex;align-items:center;justify-content:center;overflow:hidden;background:{}}}\
         .s{{display:none;position:relative;flex:none}}.s:target,.start{{display:block}}.s:target~.start{{display:none}}\
         .s img{{display:block;width:100%;height:100%;-webkit-touch-callout:none;-webkit-user-select:none;user-select:none}}body.h .s{{display:none!important}}body.h .s.hov{{display:block!important}}.s a{{position:absolute}}.s a:not([href]){{pointer-events:none}}\
         .v{{width:100%;height:100%;container-type:size}}.c{{position:relative;overflow:clip}}\
         .k{{position:absolute;pointer-events:none}}.k>div{{position:sticky}}.f{{position:sticky;left:0;bottom:0;height:0;pointer-events:none}}.f>div{{position:absolute}}.k a,.f a{{pointer-events:auto}}.c>.o{{position:absolute;left:0;top:0;pointer-events:none}}.s a:focus-visible{{outline:2px solid #0d99ff;outline-offset:2px}}.v:focus-visible{{outline:2px solid #0d99ff;outline-offset:-2px}}\
         .s a.late{{left:50%;bottom:12px;transform:translateX(-50%);max-width:90%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;\
         padding:8px 12px;border-radius:6px;background:#fff;color:#000;box-shadow:0 1px 4px #0006;font:13px system-ui,sans-serif}}\
         .s.out{{display:block!important;position:absolute;pointer-events:none;clip-path:var(--clip,none)}}.s.in{{overflow:hidden;z-index:1}}\
         .s.in a,.s.out a{{visibility:hidden;pointer-events:none}}{motion_css}\
         </style></head><body>{body}<script>{var_script}{script}</script></body></html>",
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
/// Its own box (CSS `position: sticky`) sits in one reaching from its place to past the content's
/// end by its own size, the room it can stick in, so one bigger than the box still stops at its
/// edge to the end of the scroll (the content clips that room, so it doesn't scroll further); a
/// layer that starts before the content's edge just scrolls on that axis. Its image covers what it
/// paints (a shadow too), and it stops where its own edge, not its shadow's, meets the box's. It
/// keeps its place among the scrolling layers, as in the player: the ones above it in the frame
/// follow it as one image over the content, with their links.
fn sticky_html(s: &mut String, layers: &[Pinned], area: Rect, (vw, vh): (f64, f64)) {
    let (w, h) = (area.width(), area.height());
    let (sx, sy) = (w > vw, h > vh);
    for p in layers.iter().filter(|p| p.at == ScrollPosition::Sticky) {
        let (b, pt) = (p.bounds, p.paint);
        let (x, y) = (pt.x0 - area.x0, pt.y0 - area.y0);
        let room_w = if sx { (w - x + pt.width()).max(pt.width()) } else { pt.width() };
        let _ = write!(
            s,
            "<div class=\"k\" style=\"left:{}%;top:{}%;{};{}\"><div style=\"{}{}width:{}%;aspect-ratio:{:.2}/{:.2}\">{}{}</div></div>",
            num(pct(x, w)),
            num(pct(y, h)),
            if sx { format!("right:{}%", num(-pct(pt.width(), w))) } else { format!("width:{}%", num(pct(pt.width(), w))) },
            if sy { format!("bottom:{}%", num(-pct(pt.height(), h))) } else { format!("height:{}%", num(pct(pt.height(), h))) },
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
    programs: &mut Programs,
    motions: &mut Vec<(String, String)>,
    left_out: &mut BTreeSet<String>,
) -> Result<Option<String>> {
    let (links, drag_way) = links_of(doc, node, index, programs, motions, left_out);
    if links.is_empty() {
        return Ok(None);
    }
    let mut attrs = drag_way_attr(drag_way);
    for (on, link) in &links {
        let name = on.attr();
        let _ = match (on, link) {
            // A click is a link, with its transition classes.
            (On::Click, link) => write!(attrs, " {}", link_attrs(link, groups, motions)),
            (_, Link::Screen(j, ..)) => write!(attrs, " data-{name}=\"#s{j}\""),
            (_, Link::Back) => write!(attrs, " data-{name}=\"back\""),
            (_, Link::Run(k)) => write!(attrs, " data-{name}-run=\"{k}\""),
            // Only a click has a press.
            (_, Link::Press { .. }) => Ok(()),
            (_, Link::Url { url, new_tab }) => {
                write!(attrs, " data-{name}=\"{}\"{}", attr_escape(url), if *new_tab { format!(" data-{name}-blank") } else { String::new() })
            }
        };
        // A pointer link's transition and its reverse: `data-enter-t` and so on. While hovering
        // and while pressing show at once.
        if let Link::Screen(_, (tr, ms, easing), section) = *link
            && *on != On::Click
        {
            if matches!(on, On::Enter | On::Leave | On::Drag) {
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

/// The page's navigation script, with the key script when a screen has key links and the
/// controller script when one of them is a controller button.
fn nav_script(key_names: &BTreeSet<String>) -> String {
    let pads: Vec<String> = GAMEPAD_BUTTONS.iter().map(|b| b.to_lowercase()).collect();
    let mut script = NAV_SCRIPT.to_string();
    if !key_names.is_empty() {
        script.push_str(KEY_SCRIPT);
    }
    if key_names.iter().any(|k| pads.contains(k)) {
        // In a block of its own, so its names don't meet the variable script's.
        let _ = write!(script, "{{const G={},P=[];{PAD_SCRIPT}}}", json!(pads));
    }
    script
}

/// The way an on drag must go to start its directional transition, `data-drag-d` (mostly left,
/// right, up or down; see the script), or nothing when any way does.
fn drag_way_attr(way: Option<Direction>) -> String {
    let Some(d) = way else { return String::new() };
    let way = match d {
        Direction::Left => "l",
        Direction::Right => "r",
        Direction::Top => "t",
        Direction::Bottom => "b",
    };
    format!(" data-drag-d=\"{way}\"")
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
        // A button the script runs; the link only makes it take clicks and focus.
        Link::Run(k) => format!("href=\"#\" role=\"button\" data-run=\"{k}\""),
        Link::Press { down, up, click } => {
            let mut a = String::from("href=\"#\" role=\"button\"");
            for (name, k) in [("down-run", down), ("up-run", up), ("run", click)] {
                if let Some(k) = k {
                    let _ = write!(a, " data-{name}=\"{k}\"");
                }
            }
            a
        }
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

/// The name the page's script knows a key trigger's key by: its modifiers in a fixed order and the
/// key as a browser names it (aliases such as `Right` as `ArrowRight`, the editor's punctuation
/// names such as `OpenBracket` as the character `[`), lower case: `shift+k`, `space`, `ctrl+[`,
/// `gamepad a`. None for other triggers and a trigger without a key (it never fires).
fn key_of(t: &Trigger) -> Option<String> {
    let Trigger::KeyPress { key } = t else { return None };
    let (mods, k) = KeyMods::split(key);
    (!k.is_empty()).then(|| mods.combo(browser_key(k)).to_lowercase())
}

/// A key's name as a browser's key events give it: a punctuation key as its character.
fn browser_key(k: &str) -> &str {
    match k.to_ascii_lowercase().as_str() {
        "plus" => "+",
        "minus" => "-",
        "equals" => "=",
        "openbracket" => "[",
        "closebracket" => "]",
        "opencurlybracket" => "{",
        "closecurlybracket" => "}",
        "backslash" => "\\",
        "pipe" => "|",
        "slash" => "/",
        "questionmark" => "?",
        "exclamationmark" => "!",
        "colon" => ":",
        "semicolon" => ";",
        "comma" => ",",
        "period" => ".",
        "quote" => "'",
        "backtick" => "`",
        // The toolkit's Menu key is the browser's ContextMenu.
        "menu" => "ContextMenu",
        // Its Super keys are the browser's Meta keys (by their place, `MetaLeft`).
        "superleft" => "MetaLeft",
        "superright" => "MetaRight",
        _ => key_alias(k).unwrap_or(k),
    }
}

/// Whether the page's script can hear the key `name` (a [`key_of`] name): a character, a key the
/// editor records that the browser's key events name the same way (by the UI Events key or code
/// values), or a controller button. Of the keys the editor records, browsers don't report Fn,
/// Eject, Power and Sleep.
fn heard(name: &str) -> bool {
    const NAMED: &[&str] = &[
        "space",
        "enter",
        "escape",
        "tab",
        "backspace",
        "delete",
        "insert",
        "home",
        "end",
        "pageup",
        "pagedown",
        "arrowleft",
        "arrowright",
        "arrowup",
        "arrowdown",
        "contextmenu",
        "capslock",
        "numlock",
        "scrolllock",
        "pause",
        "printscreen",
        "clear",
        "copy",
        "cut",
        "paste",
        "browserback",
        "browserforward",
        "browserrefresh",
        "browsersearch",
        "browserhome",
        "browserfavorites",
        "browserstop",
        "mediaplaypause",
        "mediatracknext",
        "mediatrackprevious",
        "mediastop",
        "audiovolumemute",
        "audiovolumedown",
        "audiovolumeup",
        "launchmail",
        "launchapp1",
        "launchapp2",
        "shiftleft",
        "shiftright",
        "controlleft",
        "controlright",
        "altleft",
        "altright",
        "metaleft",
        "metaright",
        "intlbackslash",
        "help",
        "numpadenter",
        "numpadadd",
        "numpadsubtract",
        "numpadmultiply",
        "numpaddivide",
        "numpaddecimal",
        "numpadcomma",
        "numpadequal",
        "numpad0",
        "numpad1",
        "numpad2",
        "numpad3",
        "numpad4",
        "numpad5",
        "numpad6",
        "numpad7",
        "numpad8",
        "numpad9",
    ];
    let k = KeyMods::split(name).1;
    k.chars().count() == 1
        || NAMED.contains(&k)
        || k.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=35).contains(&n))
        || GAMEPAD_BUTTONS.iter().any(|b| b.eq_ignore_ascii_case(name))
}

/// The links a hotspot makes, at most one per trigger: for each of click (or mouse down / up),
/// mouse enter, mouse leave, while hovering, on drag and while pressing, its first interaction's
/// first navigate, back or open link action (while hovering and while pressing: navigate only). A
/// trigger whose actions set variables or branch runs its interactions' actions as a program
/// instead. With an on drag link comes the direction its interaction's transition moves, if it
/// has one: only a drag that way starts it, as in the player.
/// What the page can't play goes into `left_out`; After delay is `delayed_links`', key/gamepad
/// `key_links`'.
fn links_of(
    doc: &Document,
    node: NodeId,
    index: &HashMap<NodeId, usize>,
    programs: &mut Programs,
    motions: &mut Vec<(String, String)>,
    left_out: &mut BTreeSet<String>,
) -> (Vec<(On, Link)>, Option<Direction>) {
    let mut links: Vec<(On, Link)> = Vec::new();
    let mut drag_way = None;
    let Some(n) = doc.node(node) else { return (links, drag_way) };
    // The interactions the player runs for each trigger: the first of its kind (a click's mouse
    // down, mouse up and click each), when any of them sets variables or branches.
    let firsts = |on: On| -> Vec<&Interaction> {
        let kinds: &[fn(&Trigger) -> bool] = match on {
            On::Click => &[|t| *t == Trigger::MouseDown, |t| *t == Trigger::MouseUp, |t| *t == Trigger::OnClick],
            _ => &[|_| true],
        };
        kinds.iter().filter_map(|k| n.interactions.iter().find(|it| On::of(&it.trigger) == Some(on) && k(&it.trigger))).collect()
    };
    let run: Vec<On> = [On::Click, On::Enter, On::Leave, On::Hover, On::Drag, On::Press]
        .into_iter()
        .filter(|on| firsts(*on).iter().any(|it| has_vars(&it.actions)))
        .collect();
    for it in &n.interactions {
        if matches!(it.trigger, Trigger::AfterDelay { .. } | Trigger::KeyPress { .. }) {
            continue;
        }
        let Some(on) = On::of(&it.trigger) else {
            left_out.insert(format!("\u{201c}{}\u{201d} interactions", trigger_kind(&it.trigger)));
            continue;
        };
        if it.delay_secs() > 0.0 {
            left_out.insert("delays (links act at once)".into());
        }
        if !it.bound.is_empty() {
            left_out.insert("timing from variables (each animation keeps the timing of the file's current modes)".into());
        }
        if run.contains(&on) {
            if !links.iter().any(|(o, _)| *o == on) {
                // A click's mouse down runs on the press, its mouse up on the release, and the
                // click (only when mouse up did nothing) on the click, as in the player.
                let (mut ks, mut count) = ([None; 3], 0);
                for it in firsts(on) {
                    let (k, n) = programs.add(doc, node, it, Some(on), index, motions, left_out);
                    count += n;
                    let slot = match it.trigger {
                        Trigger::MouseDown => 0,
                        Trigger::MouseUp => 1,
                        _ => 2,
                    };
                    ks[slot] = Some(k);
                }
                if count > 1 {
                    left_out.insert(format!("{}'s links after its first", on.name()));
                }
                let link = match ks {
                    [None, None, Some(k)] => Link::Run(k),
                    [down, up, click] => Link::Press { down, up, click },
                };
                if on == On::Drag {
                    drag_way = firsts(on).first().and_then(|it| it.transition.direction());
                }
                links.push((on, link));
            }
            continue;
        }
        for a in &it.actions {
            let found = match a {
                Action::Back | Action::OpenUrl { .. } if on.shows() => {
                    left_out.insert(on.shown_left_out().0.into());
                    None
                }
                // While hovering and while pressing show their frame at once.
                Action::Navigate { .. } if on.shows() => {
                    if it.transition != Transition::Instant {
                        left_out.insert(on.shown_left_out().1.into());
                    }
                    action_link(doc, &Interaction { transition: Transition::Instant, ..it.clone() }, a, index, left_out)
                }
                Action::OpenUrl { url, new_tab: true } if is_web_link(url) && pointer_tabs(on).is_some() => {
                    left_out.extend(pointer_tabs(on).map(String::from));
                    action_link(doc, it, a, index, left_out)
                }
                _ => action_link(doc, it, a, index, left_out),
            };
            let Some(found) = found else { continue };
            if links.iter().any(|(o, _)| *o == on) {
                left_out.insert(format!("{}'s links after its first", on.name()));
            } else {
                if on == On::Drag {
                    drag_way = it.transition.direction();
                }
                links.push((on, found));
            }
        }
    }
    (links, drag_way)
}

/// The key/gamepad links of `frame`: for each key (a [`key_of`] name) the first navigate, back or
/// open link action of the first interaction for it, on the frame or the first layer in it that has
/// one, as the player plays them. Keys a browser doesn't report, interactions with a hold time, and
/// what the page can't play go into `left_out`.
fn key_links(doc: &Document, frame: NodeId, index: &HashMap<NodeId, usize>, left_out: &mut BTreeSet<String>) -> Vec<(String, Link)> {
    let mut keys = BTreeSet::new();
    let mut out = Vec::new();
    for node in doc.subtree(frame) {
        let Some(n) = doc.node(node) else { continue };
        for it in &n.interactions {
            let Some(key) = key_of(&it.trigger) else { continue };
            // A hold isn't played: left out whole, it leaves its key to the next interaction for it.
            if it.hold_secs() > 0.0 {
                left_out.insert("keys and controller buttons with a hold time".into());
                continue;
            }
            if !keys.insert(key.clone()) {
                continue;
            }
            if !heard(&key) {
                if let Trigger::KeyPress { key } = &it.trigger {
                    left_out.insert(format!("the \u{201c}{}\u{201d} key (browsers don't report it)", key.trim()));
                }
                continue;
            }
            let mut link = None;
            for a in &it.actions {
                match (&link, action_link(doc, it, a, index, left_out)) {
                    (None, found) => link = found,
                    (Some(_), Some(_)) => {
                        left_out.insert("a key's links after its first".into());
                    }
                    (Some(_), None) => {}
                }
            }
            out.extend(link.map(|l| (key, l)));
        }
    }
    out
}

/// The After delay interactions in `frame`, on it or any layer in it (the player times them all
/// from when the screen shows): each one's delay in milliseconds and its first navigate, back or
/// open link action, or the program of its actions when they set variables or branch.
fn delayed_links(
    doc: &Document,
    frame: NodeId,
    index: &HashMap<NodeId, usize>,
    programs: &mut Programs,
    motions: &mut Vec<(String, String)>,
    left_out: &mut BTreeSet<String>,
) -> Vec<(u32, Link)> {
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
            if has_vars(&it.actions) {
                let (k, links) = programs.add(doc, node, it, None, index, motions, left_out);
                if links > 1 {
                    left_out.insert("a delay's links after its first".into());
                }
                out.push((ms, Link::Run(k)));
                continue;
            }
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
