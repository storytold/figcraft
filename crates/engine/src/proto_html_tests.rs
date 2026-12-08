//! Prototype as one HTML file (#2886): `file.exportPrototypeHtml` makes a page whose screens are
//! the frames and whose click interactions are links, and says what it left out.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};

fn html_of(r: &Value) -> String {
    String::from_utf8(base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap()).unwrap()
}

/// The `<section>` of screen `i`.
fn screen(html: &str, i: usize) -> &str {
    let at = html.find(&format!("<section id=\"s{i}\"")).unwrap();
    &html[at..at + html[at..].find("</section>").unwrap()]
}

#[test]
fn clicks_become_links_between_screens_and_the_rest_is_reported() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200, "name": "Home"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200, "name": "Details"})));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Go <on>"})));
    let back = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": b})));
    let bad = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 50, "width": 20, "height": 20, "parent": b})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": go, "actions": [{"type": "navigate", "dest": b}, {"type": "openUrl", "url": "https://example.com"}]}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": back, "action": {"type": "back"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": bad, "action": {"type": "openUrl", "url": "javascript:alert(1)"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": a, "trigger": {"type": "onHover"}, "action": {"type": "navigate", "dest": b}}));
    ex(&mut s, "proto.flow.add", json!({"start": b}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 2);
    let html = html_of(&r);
    let (home, details) = (screen(&html, 0), screen(&html, 1));
    assert!(home.contains("href=\"#s1\""), "the click navigates to the other screen");
    assert!(home.contains("Go &lt;on&gt;") && !html.contains("<on>"), "layer names are escaped");
    assert!(details.contains("if(history.state)history.back()"), "back only goes back to a screen the prototype showed");
    assert!(!html.contains("javascript:alert"), "only web links leave the prototype");
    assert!(details.contains("class=\"s start\""), "the flow's start shows first");
    assert!(html.find("id=\"s1\"").unwrap() > html.find("id=\"s0\"").unwrap(), "the start screen comes last, after the screens that hide it");
    assert!(home.contains("data:image/png;base64,"), "the screen's image is inside the file");
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("While hovering") && warnings.contains("http") && warnings.contains("after its first"), "{warnings}");
}

#[test]
fn a_page_without_frames_is_refused() {
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    assert!(s.execute("file.exportPrototypeHtml", &json!({})).is_err());
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    assert!(s.execute("file.exportPrototypeHtml", &json!({"page": r})).is_err(), "not a page");
}

#[test]
fn zero_size_frames_are_not_screens() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let empty = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 0, "height": 200})));
    ex(&mut s, "proto.interaction.add", json!({"id": a, "dest": empty}));
    ex(&mut s, "proto.flow.add", json!({"start": empty}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 1);
    let html = html_of(&r);
    assert!(screen(&html, 0).contains("class=\"s start\""), "a screen with an image shows first");
    assert!(!html.contains("href=\"#s1\""), "no link to a screen that isn't there");
    assert!(r["warnings"].to_string().contains("hidden frames"), "the dropped link is reported");

    ex(&mut s, "edit.delete", json!({"ids": [a]}));
    assert!(s.execute("file.exportPrototypeHtml", &json!({})).is_err(), "only zero-size frames: nothing to show");
}

#[test]
fn hidden_sections_hide_their_frames_and_unplayed_link_details_are_reported() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 1000, "y": 0, "width": 100, "height": 100})));
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 2000, "y": 0, "width": 100, "height": 100})));
    let shown = idv(&ex(&mut s, "node.create", json!({"type": "section", "x": 900, "y": -100, "width": 400, "height": 400})));
    let hidden = idv(&ex(&mut s, "node.create", json!({"type": "section", "x": 1900, "y": -100, "width": 400, "height": 400})));
    ex(&mut s, "node.reparent", json!({"ids": [b], "parent": shown}));
    ex(&mut s, "node.reparent", json!({"ids": [c], "parent": hidden}));
    ex(&mut s, "node.set", json!({"ids": [hidden], "visible": false}));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": a})));
    let later = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 50, "width": 20, "height": 20, "parent": a})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": go, "actions": [{"type": "navigate", "dest": shown}, {"type": "openUrl", "url": "https://example.com"}]}),
    );
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": later, "trigger": {"type": "mouseDown"}, "delayMs": 500, "action": {"type": "navigate", "dest": b}}),
    );
    ex(&mut s, "proto.flow.add", json!({"start": c}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 2, "the frame in the hidden section is not a screen");
    let html = html_of(&r);
    assert!(screen(&html, 0).contains("class=\"s start\""), "a flow starting in a hidden section falls back to the first screen");
    assert!(screen(&html, 0).contains("href=\"#s1\""), "the section link opens its frame");
    let warnings = r["warnings"].to_string();
    for w in ["after its first", "delays", "section"] {
        assert!(warnings.contains(w), "{w}: {warnings}");
    }
}

#[test]
fn scrolling_frames_are_reported() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    assert!(!ex(&mut s, "file.exportPrototypeHtml", json!({}))["warnings"].to_string().contains("scrolling"));
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"overflow": "vertical"}}));
    assert!(ex(&mut s, "file.exportPrototypeHtml", json!({}))["warnings"].to_string().contains("scrolling"));
}

#[test]
fn after_delays_follow_their_link_once_the_screen_has_shown() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200, "name": "Splash"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200, "name": "Home"})));
    let inner = idv(&ex(&mut s, "shape.rectangle", json!({"x": 210, "y": 10, "width": 20, "height": 20, "parent": b})));
    ex(&mut s, "proto.interaction.add", json!({"id": a, "trigger": {"type": "afterDelay", "ms": 1500}, "action": {"type": "navigate", "dest": b}}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": inner, "trigger": {"type": "afterDelay", "ms": 3000}, "actions": [{"type": "back"}, {"type": "openUrl", "url": "https://example.com"}]}),
    );
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": b, "trigger": {"type": "afterDelay", "ms": 9000}, "action": {"type": "openUrl", "url": "https://example.com/x"}}),
    );

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let (splash, home) = (screen(&html, 0), screen(&html, 1));
    assert!(splash.contains("<a hidden data-after=\"1500\" href=\"#s1\">"), "{splash}");
    assert!(home.contains("<a hidden data-after=\"3000\" href=\"javascript:if(history.state)history.back()\">"), "a layer's delay counts too");
    assert!(home.contains("data-after=\"9000\" href=\"https://example.com/x\" target=\"_blank\""), "open link in a new tab");
    assert_eq!(splash.matches("<a ").count(), 1, "a delay alone makes no click area");
    assert!(!html.contains("http://") && !html.contains("@font-face") && !html.contains(" src=\"http"), "no network or fonts");
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("After delay"), "{warnings}");
    assert!(warnings.contains("a delay's links after its first"), "{warnings}");
}

/// Plays an exported page's script against a small stand-in for a browser on a clock of its own:
/// timers past the browser's limit fire at once, hash changes arrive as tasks after the timers
/// already due, and a new tab opened without a click is blocked. A test's scenario follows it:
/// `step(ms, name)` runs the clock to `ms` and notes what shows as `name`, `tap(screen, layer)`
/// clicks a layer's link, `away(ms)` leaves the page until `ms` and comes back to it.
const PAGE_HARNESS: &str = r##"
const fs = require('fs');
const html = fs.readFileSync(process.argv[process.argv.length - 1], 'utf8');
let now = 0, seq = 0, timers = [];
const setTimeout = (f, d) => { d = +d; if (!(d <= 2147483647)) d = 1; const id = ++seq; timers.push({ id, at: now + Math.max(d, 0), f }); return id; };
const clearTimeout = id => { timers = timers.filter(x => x.id !== id); };
const advance = to => { for (;;) { timers.sort((a, b) => a.at - b.at || a.id - b.id); const n = timers[0]; if (!n || n.at > to) break; timers.shift(); now = n.at; n.f(); } now = to; };
const hashListeners = [], clicks = [], visits = [], opened = [];
let entries = [{ hash: '', state: null }], idx = 0;
const hashchange = () => setTimeout(() => hashListeners.forEach(f => f()), 0);
const location = {
  get hash() { return entries[idx].hash; },
  set hash(v) { if (v === entries[idx].hash) return; entries = entries.slice(0, idx + 1); entries.push({ hash: v, state: null }); idx++; visits.push(v); hashchange(); },
};
const history = {
  get state() { return entries[idx].state; },
  replaceState(s) { entries[idx].state = s; },
  back() {
    setTimeout(() => {
      if (idx === 0) return;
      const was = entries[idx--].hash;
      visits.push(entries[idx].hash);
      if (entries[idx].hash !== was) hashListeners.forEach(f => f());
    }, 0);
  },
};
const sections = [];
for (const m of html.matchAll(/<section id="(s\d+)" class="([^"]*)"[^>]*>([\s\S]*?)<\/section>/g)) {
  const s = { id: m[1], classList: { contains: c => m[2].split(' ').includes(c) }, anchors: [] };
  for (const am of m[3].matchAll(/<a ([^>]*)>([^<]*)<\/a>/g)) {
    const at = {};
    for (const x of am[1].matchAll(/([\w-]+)(?:="([^"]*)")?/g)) at[x[1]] = x[2] ?? '';
    const href = at.href || '';
    const a = {
      text: am[2], label: at['aria-label'], href: href.startsWith('#') ? 'file:///p.html' + href : href, hash: href.startsWith('#') ? href : '',
      target: at.target || '', hidden: 'hidden' in at, className: '', dataset: { after: at['data-after'] },
      matches: sel => sel === '[href^="#s"]' && href.startsWith('#s'), closest: () => a,
      click() {
        let prevented = false;
        clicks.forEach(l => l({ target: a, preventDefault() { prevented = true; } }));
        if (prevented) return;
        if (href.startsWith('javascript:')) new Function('history', href.slice(11))(history);
        else if (href.startsWith('#')) location.hash = href;
      },
    };
    s.anchors.push(a);
  }
  s.querySelectorAll = sel => (sel === 'a[data-after]' ? s.anchors.filter(a => a.dataset.after !== undefined) : []);
  sections.push(s);
}
const all = () => sections.flatMap(s => s.anchors);
const document = {
  addEventListener: (k, f) => clicks.push(f),
  getElementById: id => sections.find(s => s.id === id) || null,
  querySelector: sel => (sel === '.start' ? sections.find(s => s.classList.contains('start')) : null),
  querySelectorAll: sel => (sel === '.late' ? all().filter(a => a.className === 'late') : []),
};
const open = u => { opened.push(u); return null; };
const performance = { now: () => now };
const pageListeners = { pagehide: [], pageshow: [] };
const addEventListener = (k, f) => { if (k === 'hashchange') hashListeners.push(f); else if (pageListeners[k]) pageListeners[k].push(f); };
const a = html.indexOf('<script>') + 8;
new Function('document', 'location', 'history', 'performance', 'setTimeout', 'clearTimeout', 'open', 'addEventListener', html.slice(a, html.indexOf('</' + 'script>', a)))(
  document, location, history, performance, setTimeout, clearTimeout, open, addEventListener);
const out = {};
const snap = k => { out[k] = { hash: location.hash, visits: visits.slice(), opened: opened.slice(), shown: all().filter(a => !a.hidden && a.className === 'late').map(a => a.text) }; };
const step = (to, k) => { advance(to); snap(k); };
const tap = (id, label) => { sections.find(s => s.id === id).anchors.find(a => a.label === label).click(); };
// The tab leaves for another page until `to`, then the browser brings this one back from its
// cache: the page's timers stand still meanwhile, and those still set run on return.
const away = to => { pageListeners.pagehide.forEach(f => f({ persisted: true })); now = to; pageListeners.pageshow.forEach(f => f({ persisted: true })); };
"##;

/// What the page's script did in `scenario` (see `PAGE_HARNESS`), or `None` without Node.js.
fn play(html: &str, scenario: &str) -> Option<Value> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let dir = crate::plugins_tests::TempDir(std::env::temp_dir().join(format!("figcraft-proto-html-{}-{}", std::process::id(), html.len())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let page = dir.0.join("prototype.html");
    std::fs::write(&page, html).unwrap();
    let child = Command::new("node").arg("-").arg(&page).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping the page's script: Node.js is unavailable");
            return None;
        }
        Err(e) => panic!("{e}"),
    };
    let script = format!("{PAGE_HARNESS}{scenario}\nconsole.log(JSON.stringify(out));\n");
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

#[test]
fn delay_timers_count_from_when_their_screen_shows_and_stop_when_it_changes() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 100})));
    let home = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": b, "name": "Home"})));
    // Two delays due at once on A: only the first may act.
    for dest in [b, c] {
        ex(
            &mut s,
            "proto.interaction.add",
            json!({"id": a, "trigger": {"type": "afterDelay", "ms": 1000}, "action": {"type": "navigate", "dest": dest}}),
        );
    }
    ex(&mut s, "proto.interaction.add", json!({"id": b, "trigger": {"type": "afterDelay", "ms": 3000}, "action": {"type": "navigate", "dest": c}}));
    ex(&mut s, "proto.interaction.add", json!({"id": home, "action": {"type": "navigate", "dest": a}}));
    // Longer than a browser's timer holds.
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": c, "trigger": {"type": "afterDelay", "ms": 3_000_000_000_u32}, "action": {"type": "openUrl", "url": "https://example.com/next"}}),
    );
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let scenario = "step(1000, 'first'); advance(1500); tap('s1', 'Home'); step(1500, 'clicked'); step(4500, 'beforeRestart'); \
                    step(5600, 'restarted'); step(5600 + 2.5e9, 'longWait'); step(5600 + 3e9, 'longDone');";
    let Some(r) = play(&html, scenario) else { return };

    assert_eq!(r["first"]["visits"], json!(["#s1"]), "of two delays due at once, only the first acts");
    assert_eq!(r["clicked"]["hash"], "#s0", "a click before B's delay leaves B");
    assert_eq!(r["beforeRestart"]["visits"], json!(["#s1", "#s0", "#s1"]), "B's first timer stopped with the click");
    assert_eq!(r["restarted"]["hash"], "#s2", "back on B, its delay counts again from when it showed");
    assert_eq!(r["longWait"]["opened"], json!([]), "a long delay waits it out");
    assert_eq!(r["longDone"]["opened"], json!(["https://example.com/next"]));
    assert_eq!(r["longDone"]["shown"], json!(["https://example.com/next"]), "a blocked new tab shows its link to click");
}

#[test]
fn going_back_shows_a_screen_whose_delays_count_again() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    let again = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Again"})));
    let back = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Back"})));
    ex(&mut s, "proto.interaction.add", json!({"id": again, "action": {"type": "navigate", "dest": a}}));
    ex(&mut s, "proto.interaction.add", json!({"id": back, "action": {"type": "back"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": a, "trigger": {"type": "afterDelay", "ms": 1000}, "action": {"type": "navigate", "dest": b}}));
    ex(&mut s, "proto.interaction.add", json!({"id": b, "trigger": {"type": "afterDelay", "ms": 500}, "action": {"type": "back"}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    // The start screen opens without a fragment; its link to itself adds an entry with one, and
    // Back returns to the entry without: the same screen.
    let scenario = "advance(200); tap('s0', 'Again'); advance(300); tap('s0', 'Back'); step(1250, 'backOnStart'); step(1300, 'delayAfterBack'); \
                    step(1799, 'beforeDelayedBack'); step(1800, 'delayedBack'); step(2799, 'beforeAgain'); step(2800, 'again');";
    let Some(r) = play(&html, scenario) else { return };

    assert_eq!(r["backOnStart"]["visits"], json!(["#s0", ""]), "{r}");
    assert_eq!(r["backOnStart"]["hash"], "", "A's delay counts from the Back, not from the start");
    assert_eq!(r["delayAfterBack"]["hash"], "#s1", "back on the same screen, its delay still runs");
    assert_eq!(r["beforeDelayedBack"]["hash"], "#s1");
    assert_eq!(r["delayedBack"]["hash"], "", "B's delay goes back");
    assert_eq!(r["beforeAgain"]["hash"], "", "A's delay counts from when the delayed Back showed it");
    assert_eq!(r["again"]["visits"], json!(["#s0", "", "#s1", "", "#s1"]), "{r}");
}

#[test]
fn coming_back_from_a_link_in_the_same_tab_counts_the_delay_again() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100}));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 100})));
    let leave = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Leave"})));
    ex(&mut s, "proto.interaction.add", json!({"id": leave, "action": {"type": "openUrl", "url": "https://example.com", "openInNewTab": false}}));
    ex(&mut s, "proto.interaction.add", json!({"id": a, "trigger": {"type": "afterDelay", "ms": 1000}, "action": {"type": "navigate", "dest": b}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let scenario = "advance(500); tap('s0', 'Leave'); away(5000); step(5000, 'returned'); step(5999, 'beforeDue'); step(6000, 'due');";
    let Some(r) = play(&html, scenario) else { return };

    assert_eq!(r["returned"]["hash"], "", "the delay didn't run out while the viewer was away");
    assert_eq!(r["beforeDue"]["hash"], "", "it counts from the return");
    assert_eq!(r["due"]["hash"], "#s2");
}
