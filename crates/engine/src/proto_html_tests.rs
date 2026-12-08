//! Prototype as one HTML file (#2886): `file.exportPrototypeHtml` makes a page whose screens are
//! the frames and whose click interactions are links (its script plays key and controller ones),
//! and says what it left out.

use base64::Engine as _;
use figcraft_doc::NodeId;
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
    ex(&mut s, "proto.interaction.add", json!({"id": a, "trigger": {"type": "onPress"}, "action": {"type": "navigate", "dest": b}}));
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
    assert!(warnings.contains("While pressing") && warnings.contains("http") && warnings.contains("after its first"), "{warnings}");
}

#[test]
fn mouse_enter_leave_and_hover_follow_the_pointer() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    let enter = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})));
    let leave = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 50, "width": 20, "height": 20, "parent": a})));
    let hover = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 90, "width": 20, "height": 20, "parent": a})));
    let web = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": b})));
    ex(&mut s, "proto.interaction.add", json!({"id": enter, "trigger": {"type": "mouseEnter"}, "action": {"type": "navigate", "dest": b}}));
    ex(&mut s, "proto.interaction.add", json!({"id": enter, "action": {"type": "openUrl", "url": "https://example.com/click"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": leave, "trigger": {"type": "mouseLeave"}, "action": {"type": "back"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": hover, "trigger": {"type": "onHover"}, "action": {"type": "navigate", "dest": b}}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": web, "trigger": {"type": "mouseEnter"}, "action": {"type": "openUrl", "url": "https://example.com/?a=1&b=2"}}),
    );
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": web, "trigger": {"type": "mouseLeave"}, "action": {"type": "openUrl", "url": "javascript:alert(1)"}}),
    );

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let (home, details) = (screen(&html, 0), screen(&html, 1));
    assert!(
        home.contains("<a data-enter=\"#s1\" href=\"https://example.com/click\" target=\"_blank\""),
        "a layer's click and mouse enter share its hotspot: {home}"
    );
    assert!(home.contains("<a data-leave=\"back\""), "mouse leave goes back, without a click link");
    assert!(home.contains("<a data-hover=\"#s1\""), "while hovering shows the other screen");
    assert!(details.contains("data-enter=\"https://example.com/?a=1&amp;b=2\""), "web links on mouse enter, escaped");
    assert!(!details.contains("data-leave") && !html.contains("javascript:alert"), "only web links leave the prototype");
    for js in ["pointermove", "pointerleave", "dataset", "classList.add('hov')", "a:not([href]){pointer-events:none}"] {
        assert!(html.contains(js), "the script follows the pointer: {js}");
    }
    let warnings = r["warnings"].to_string();
    for w in ["While hovering", "Mouse enter", "Mouse leave"] {
        assert!(!warnings.contains(w), "{w} is exported: {warnings}");
    }
    assert!(warnings.contains("http"), "{warnings}");
}

/// A browser just big enough for the exported script: screens are 100 by 100 at the origin, so a
/// hotspot's percentages are its pixels, and a click goes to the top-most hotspot under it that the
/// page's style lets take pointer events. `PAGE` holds the page without its script, `SCRIPT` the script.
const STUB: &str = r#"
const listeners = (o) => { o.l = {}; o.addEventListener = (t, f) => (o.l[t] = o.l[t] || []).push(f); o.fire = (t, e) => (o.l[t] || []).forEach((f) => f(e)); return o; };
const classes = (init) => { const s = new Set(init); return { add: (c) => s.add(c), remove: (c) => s.delete(c), contains: (c) => s.has(c) }; };
const sections = {};
const screenBox = () => ({ left: 0, top: 0, right: 100, bottom: 100 });
for (const m of PAGE.matchAll(/<section id="(s\d+)" class="([^"]*)"(.*?)<\/section>/g)) {
  // A scrolling screen: its box is the screen, its content as wide and as tall as its aspect ratio
  // says, moved up by the box's `scrollTop`.
  const c = m[3].match(/<div class="c" style="[^"]*aspect-ratio:([\d.]+)\/([\d.]+)/);
  const box = c && { scrollTop: 0, getBoundingClientRect: screenBox };
  const tall = c ? (100 * +c[2]) / +c[1] : 100;
  const anchors = [...m[3].matchAll(/<a([^>]*)>/g)].map((t) => {
    const attr = (n) => { const v = t[1].match(new RegExp(' ' + n + '="([^"]*)"')); return v && v[1].replace(/&amp;/g, '&'); };
    const pc = (n) => +t[1].match(new RegExp(n + ':([\\d.]+)%'))[1];
    const a = { href: attr('href'), name: attr('aria-label'), dataset: {} };
    for (const d of t[1].matchAll(/ data-([a-z-]+)(?:="([^"]*)")?/g)) a.dataset[d[1].replace(/-(\w)/g, (_, c) => c.toUpperCase())] = d[2] === undefined ? '' : d[2].replace(/&amp;/g, '&');
    a.hash = a.href;
    a.closest = () => a;
    a.matches = (sel) => sel === '[href^="' + '#s"]' && !!a.href && a.href.startsWith('#s');
    const [x, y, w, h] = [pc('left'), pc('top'), pc('width'), pc('height')];
    const top = () => (y * tall) / 100 - (box ? box.scrollTop : 0);
    a.getBoundingClientRect = () => ({ left: x, top: top(), right: x + w, bottom: top() + (h * tall) / 100 });
    return a;
  });
  sections[m[1]] = {
    id: m[1],
    classList: classes(m[2].split(' ')),
    querySelectorAll: (sel) => (sel === 'a[data-after]' ? anchors.filter((a) => a.dataset.after !== undefined) : anchors),
    querySelector: (s) => (s === '.v' ? box : null),
    getBoundingClientRect: screenBox,
    box,
  };
}
const opened = [];
let entries = [{ hash: '', state: null }], at = 0;
const win = listeners({});
global.addEventListener = win.addEventListener;
// `hashchange` comes later, as a task of its own: here only at the next check, after any pointer
// events in between.
let changed = 0;
const settle = () => { for (; changed > 0; changed--) win.fire('hashchange', {}); };
global.location = {
  get hash() { return entries[at].hash; },
  set hash(v) { entries = entries.slice(0, at + 1); entries.push({ hash: v, state: null }); at++; changed++; },
  set href(v) { opened.push(v); },
};
global.history = { get state() { return entries[at].state; }, replaceState: (s) => (entries[at].state = s), back: () => { if (at > 0) { at--; changed++; } } };
// A new tab without a click: the browser opens it, or blocks it as a pop-up and returns null.
let blocked = false;
global.open = (u) => (blocked ? null : (opened.push('tab:' + u), {}));
global.matchMedia = () => ({ matches: false });
const all = Object.values(sections);
global.document = listeners({
  body: { classList: classes() },
  documentElement: listeners({}),
  querySelector: (s) =>
    s === '.start' ? all.find((x) => x.classList.contains('start')) : s === '.s:target' ? sections[location.hash.slice(1)] || null : sections[s.slice(1)],
  querySelectorAll: () => [],
});
eval(SCRIPT);
const visible = () => all.find((x) => x.classList.contains('hov')) || sections[location.hash.slice(1)] || document.querySelector('.start');
const shown = () => (document.body.classList.contains('h') ? visible().id + ' (hover)' : location.hash || 'start');
const mouse = { pointerType: 'mouse' }, touch = { pointerType: 'touch' };
const move = (x, y, e = mouse) => document.fire('pointermove', { ...e, clientX: x, clientY: y });
const takesClicks = (a) => a.href || !PAGE.includes('.s a:not([href]){pointer-events:none}');
const clickAt = (x, y) => {
  const r = (a) => a.getBoundingClientRect();
  const top = visible().querySelectorAll().filter((a) => takesClicks(a) && x >= r(a).left && x < r(a).right && y >= r(a).top && y < r(a).bottom).pop();
  document.fire('click', { target: top || { closest: () => null }, preventDefault() {} });
};
const check = (what, got, want) => { if (got !== want) { console.error(what + ': got ' + got + ', want ' + want); process.exit(1); } settle(); };
const restart = (hash) => { entries = [{ hash, state: null }]; at = 0; changed = 1; settle(); };

move(10, 10);
check('hovering shows its screen', shown(), 's1 (hover)');
move(12, 12);
check('the hidden hotspot is not left while the pointer stays in its place', shown(), 's1 (hover)');
check('hovering makes no history entry', entries.length, 1);
move(30, 30);
check('leaving its place returns, then its mouse leave fires', shown(), '#s2');
check('mouse leave marks its entry', history.state.i, 1);
check('the hover screen\'s own hotspots are not left', entries.length, 2);

restart('');
move(10, 10);
document.documentElement.fire('pointerleave', mouse);
check('leaving the window also leaves the hotspot', shown(), '#s2');

restart('');
move(50, 10);
check('mouse enter navigates', shown(), '#s1');
move(50, 50);
check('mouse enter goes back to a screen the prototype showed', shown(), 'start');

restart('#s1');
move(50, 50);
move(10, 10);
move(30, 30);
check('back never leaves the prototype at the start of its history', shown(), '#s1');
check('nothing opened', opened.length, 0);

restart('');
move(50, 80);
move(51, 81);
check('the screen change is not a mouse leave: its back stays undone', shown(), '#s1');
check('one entry', entries.length, 2);

restart('');
move(15, 55, touch);
check('a touch does not hover', shown(), 'start');
clickAt(15, 55);
check('a click passes the hover-only layer on top to the clicking one below', shown(), '#s1');

restart('');
move(15, 55);
check('the top-most layer that hovers shows its screen, past one on top that only leaves', shown(), 's2 (hover)');
move(25, 65);
check('leaving the hovering layer returns', shown(), 'start');
move(35, 75);
check('the layer on top enters and leaves too', shown(), '#s2');

restart('');
move(80, 80);
check('a web link on mouse enter', opened.join(), 'https://example.com/?a=1&b=2');

restart('');
move(25, 10);
move(15, 10);
check('a Back with nowhere to go does not stop the hover it moved onto', shown(), 's1 (hover)');

restart('#s0');
move(15, 15);
check('hovering over a screen the history is on', shown(), 's1 (hover)');
move(5, 5);
check('a link to the screen under the hover screen shows it', shown(), '#s0');
check('without a second entry for it', entries.length, 1);

restart('');
move(15, 15);
move(5, 5);
check('a link to the start screen under a hover screen, opened without a fragment, shows it', shown(), 'start');
check('without an entry for it', entries.length, 1);

for (const block of [false, true]) {
  restart('');
  opened.length = 0;
  blocked = block;
  move(80, 20);
  check(block ? 'a blocked new tab opens the link here' : 'a new tab on mouse enter', opened.join(), block ? 'https://example.com/new' : 'tab:https://example.com/new');
}
blocked = false;

const withHistory = () => { restart(''); entries.push({ hash: '#s0', state: { i: 1 } }); at = 1; changed = 1; settle(); };
for (const before of [restart, withHistory]) {
  before('');
  const was = shown();
  move(15, 15);
  check('hovering', shown(), 's1 (hover)');
  clickAt(15, 15);
  check('a clicked Back on a hover screen returns to the screen under it', shown(), was);
  check('without leaving it in history', at, entries.length - 1);
}
withHistory();
move(16, 4);
move(16, 5);
check('a mouse enter Back on a hover screen returns to the screen under it', shown(), '#s0');
check('and stays on its entry', at, 1);

// `s3` scrolls: 170 tall in a box 100 tall, a hover hotspot at 150 to 170, below the box.
restart('#s3');
move(50, 160);
check('a hotspot scrolled out of view does not hover where it would be', shown(), '#s3');
move(50, 60);
sections.s3.box.scrollTop = 100;
document.fire('scroll', {});
check('scrolling it under a still pointer hovers it', shown(), 's0 (hover)');
move(50, 95);
check('its hover ends where it leaves the box, not where the hotspot would go on', shown(), '#s3');
console.log('ok');
"#;

#[test]
fn hover_triggers_play_in_the_page_script() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 100})));
    let layer = |s: &mut Session, parent: NodeId, x: i64, y: i64, name: &str| {
        idv(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": 20, "height": 20, "parent": parent, "name": name})))
    };
    // A screen that scrolls down to a hover hotspot below its edge.
    let d = idv(&ex(&mut s, "frame.create", json!({"x": 600, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "node.set", json!({"ids": [d], "props": {"overflow": "vertical"}}));
    let below = layer(&mut s, d, 40, 150, "below");
    ex(&mut s, "proto.interaction.add", json!({"id": below, "trigger": {"type": "onHover"}, "dest": a}));
    let (hover, enter, tap) = (layer(&mut s, a, 0, 0, "hover"), layer(&mut s, a, 40, 0, "enter"), layer(&mut s, a, 0, 40, "tap"));
    // Above the clicking `tap`, a layer that only leaves.
    let cover = layer(&mut s, a, 10, 50, "cover");
    let (web, bounce) = (layer(&mut s, a, 70, 70, "web"), layer(&mut s, a, 40, 70, "bounce"));
    let noback = layer(&mut s, a, 20, 0, "noback");
    let newtab = layer(&mut s, a, 70, 10, "newtab");
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": newtab, "trigger": {"type": "mouseEnter"}, "action": {"type": "openUrl", "url": "https://example.com/new"}}),
    );
    let (leave, back) = (layer(&mut s, b, 0, 0, "leave"), layer(&mut s, b, 40, 40, "back"));
    // Inside where `hover` is, on its hover screen: a link back to the screen under it.
    let home = idv(&ex(&mut s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 6, "height": 6, "parent": b, "name": "home"})));
    let add = |s: &mut Session, id: NodeId, trigger: &str, action: Value| {
        ex(s, "proto.interaction.add", json!({"id": id, "trigger": {"type": trigger}, "action": action}));
    };
    add(&mut s, hover, "onHover", json!({"type": "navigate", "dest": b}));
    add(&mut s, hover, "mouseLeave", json!({"type": "navigate", "dest": c}));
    add(&mut s, enter, "mouseEnter", json!({"type": "navigate", "dest": b}));
    add(&mut s, tap, "onHover", json!({"type": "navigate", "dest": c}));
    add(&mut s, tap, "onClick", json!({"type": "navigate", "dest": b}));
    add(&mut s, cover, "mouseLeave", json!({"type": "navigate", "dest": c}));
    add(&mut s, bounce, "mouseEnter", json!({"type": "navigate", "dest": b}));
    add(&mut s, bounce, "mouseLeave", json!({"type": "back"}));
    add(&mut s, web, "mouseEnter", json!({"type": "openUrl", "url": "https://example.com/?a=1&b=2", "newTab": false}));
    add(&mut s, leave, "mouseLeave", json!({"type": "back"}));
    add(&mut s, back, "mouseEnter", json!({"type": "back"}));
    add(&mut s, noback, "mouseLeave", json!({"type": "back"}));
    add(&mut s, home, "mouseEnter", json!({"type": "navigate", "dest": a}));
    // Back on the hover screen, within where `hover` is: clicked, and on mouse enter.
    let clickback = idv(&ex(&mut s, "shape.rectangle", json!({"x": 12, "y": 12, "width": 6, "height": 6, "parent": b})));
    let enterback = idv(&ex(&mut s, "shape.rectangle", json!({"x": 14, "y": 2, "width": 4, "height": 4, "parent": b})));
    add(&mut s, clickback, "onClick", json!({"type": "back"}));
    add(&mut s, enterback, "mouseEnter", json!({"type": "back"}));

    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let script = &html[html.find("<script>").unwrap() + 8..html.find("</script>").unwrap()];
    let page = html.replace(script, "");
    let source =
        format!("const PAGE = {};\nconst SCRIPT = {};\n{STUB}", serde_json::to_string(&page).unwrap(), serde_json::to_string(script).unwrap());
    let path = std::env::temp_dir().join(format!("figcraft-proto-html-{}.js", std::process::id()));
    std::fs::write(&path, source).unwrap();
    let run = std::process::Command::new("node").arg(&path).output();
    let _ = std::fs::remove_file(&path);
    match run {
        // Without Node.js there is nothing to run the script; the markup tests above still hold.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => eprintln!("node not found: the page script was not run"),
        Err(e) => panic!("{e}"),
        Ok(out) => assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
    }
}

#[test]
fn hover_triggers_report_what_they_cannot_play() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    let back = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})));
    let late = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 50, "width": 20, "height": 20, "parent": a})));
    let tab = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 90, "width": 20, "height": 20, "parent": a})));
    ex(&mut s, "proto.interaction.add", json!({"id": back, "trigger": {"type": "onHover"}, "action": {"type": "back"}}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": late, "trigger": {"type": "mouseLeave"}, "delayMs": 300, "actions": [{"type": "navigate", "dest": b}, {"type": "back"}]}),
    );
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": tab, "trigger": {"type": "mouseEnter"}, "action": {"type": "openUrl", "url": "https://example.com", "newTab": true}}),
    );

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let home = screen(&html_of(&r), 0).to_string();
    assert!(!home.contains("data-hover"), "while hovering only shows frames");
    assert!(home.contains("<a data-leave=\"#s1\""), "a delayed mouse leave acts at once");
    assert!(home.contains("data-enter=\"https://example.com\" data-enter-blank"), "a new tab stays a new tab");
    let warnings = r["warnings"].to_string();
    for w in ["while hovering (it shows a frame)", "delays", "a mouse leave's links after its first", "pop-ups"] {
        assert!(warnings.contains(w), "{w}: {warnings}");
    }
}

fn key(s: &mut Session, id: figcraft_doc::NodeId, key: &str, action: Value) {
    ex(s, "proto.interaction.add", json!({"id": id, "trigger": {"type": "keyPress", "key": key}, "action": action}));
}

#[test]
fn key_triggers_follow_their_links_while_their_screen_is_shown() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200, "name": "Home"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 200})));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Go"})));
    let later = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 50, "width": 20, "height": 20, "parent": a})));
    // A layer that is clicked and has a key of its own: both play.
    ex(&mut s, "proto.interaction.add", json!({"id": go, "dest": c}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": go, "trigger": {"type": "keyPress", "key": "Right"}, "dest": b, "transition": {"type": "push", "direction": "left"}}),
    );
    // The same key on a later layer never plays (the player takes the first), so it isn't exported.
    key(&mut s, later, "ArrowRight", json!({"type": "navigate", "dest": c}));
    key(&mut s, a, "Shift+K", json!({"type": "openUrl", "url": "https://example.com/?a=1&b=\"2\"", "newTab": true}));
    key(&mut s, a, "Ctrl+O", json!({"type": "openOverlay", "dest": c}));
    key(&mut s, b, "Space", json!({"type": "back"}));
    key(&mut s, c, "", json!({"type": "back"}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let home = screen(&html, 0);
    assert!(home.contains("<a href=\"#s2\" aria-label=\"Go\""), "the click still links: {home}");
    // `Right` and `ArrowRight` are the same key; the link plays its push both ways, as a click's.
    let right = &home[home.find("<a href=\"#s1\"").unwrap()..];
    let right = &right[..right.find("</a>").unwrap()];
    assert!(
        right.starts_with("<a href=\"#s1\" data-t=\"") && right.contains(" data-r=\"") && right.ends_with(" hidden data-key=\"arrowright\">"),
        "{right}"
    );
    let push = class_of(right, "t").unwrap();
    assert!(style(&html).contains(&format!("{push} .out .m{{transform:translate(-100%,0%)}}")), "{}", style(&html));
    assert_eq!(home.matches("data-key=\"arrowright\"").count(), 1, "one link per key: {home}");
    assert!(!home.contains("href=\"#s2\" hidden"), "the later layer's key isn't exported: {home}");
    assert!(
        home.contains(
            "<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\" target=\"_blank\" rel=\"noopener noreferrer\" hidden data-key=\"shift+k\"></a>"
        ),
        "{home}"
    );
    assert!(!home.contains("ctrl+o"), "a key whose action the page can't play has no link: {home}");
    assert!(
        screen(&html, 1).contains("<a href=\"javascript:if(history.state)history.back()\" hidden data-key=\"space\"></a>"),
        "{}",
        screen(&html, 1)
    );
    assert!(!screen(&html, 2).contains("data-key"), "a trigger without a key never fires: {}", screen(&html, 2));

    // The script listens for keys and clicks the shown screen's link for one.
    assert!(html.contains("addEventListener('keydown'") && html.contains("s=shown()") && html.contains("a.click()"), "{html}");
    assert!(!html.contains("getGamepads"), "no controller polling without controller triggers");
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("Key/Gamepad"), "{warnings}");
    assert!(warnings.contains("overlays"), "what a key's action can't play is still reported: {warnings}");
}

#[test]
fn punctuation_keys_go_by_the_character_a_browser_names() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    // The editor records keys by its toolkit's names.
    let recorded = [
        "OpenBracket",
        "Ctrl+CloseBracket",
        "Shift+Plus",
        "Shift+Questionmark",
        "Equals",
        "Backslash",
        "Quote",
        "F5",
        "CapsLock",
        "NumLock",
        "ScrollLock",
        "Pause",
        "Menu",
        "Copy",
        "NotAKey",
    ];
    for k in recorded {
        key(&mut s, a, k, json!({"type": "navigate", "dest": b}));
    }
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let home = screen(&html, 0);
    // Punctuation as its character; named keys as the browser's key values (Menu is ContextMenu).
    let heard = ["[", "ctrl+]", "shift++", "shift+?", "=", "\\", "'", "f5", "capslock", "numlock", "scrolllock", "pause", "contextmenu", "copy"];
    for k in heard {
        assert!(home.contains(&format!("hidden data-key=\"{k}\"></a>")), "{k}: {home}");
    }
    assert!(!home.contains("data-key=\"notakey\""), "{home}");
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("NotAKey\u{201d} key (browsers don't report it)"), "a key the page can't hear is reported: {warnings}");
    assert_eq!(warnings.matches("browsers don't report").count(), 1, "the keys browsers report aren't: {warnings}");
    // The script reads punctuation keys by their place too, as the same characters.
    assert!(html.contains("const C={BracketLeft:'[',BracketRight:']',Equal:'=',"), "{html}");
}

/// Runs the exported page's own script in Node against a stand-in for the browser's page: screens
/// and links read from the HTML, `:target` from the URL fragment, history with its states, and the
/// click on a link a browser makes (a `#s…` fragment, `javascript:`, or a web link opened). Presses
/// each key of `presses` and answers the screen shown after each, the transition classes played
/// and the web links opened.
const PLAYER_JS: &str = r##"const fs=require('fs');
const html=fs.readFileSync(process.argv[2],'utf8'),presses=JSON.parse(fs.readFileSync(process.argv[3],'utf8'));
const open='<scr'+'ipt>',close='</scr'+'ipt>',js=html.slice(html.indexOf(open)+open.length,html.lastIndexOf(close));
const played=[],opened=[],queue=[],win={};let docClick=null;
const flush=()=>{while(queue.length){const t=queue.shift();if(win[t])win[t]()}};
const hist={entries:[{hash:'',state:null}],i:0,get state(){return this.entries[this.i].state},replaceState(st){this.entries[this.i].state=st},back(){if(this.i>0){this.i--;loc.h=this.entries[this.i].hash;queue.push('hashchange')}}};
const loc={h:'',get hash(){return this.h},set hash(v){if(v===this.h)return;this.h=v;hist.entries.splice(hist.i+1);hist.entries.push({hash:v,state:null});hist.i++;queue.push('hashchange')}};
const unescape=s=>s.replace(/&quot;/g,'"').replace(/&#39;/g,"'").replace(/&lt;/g,'<').replace(/&gt;/g,'>').replace(/&amp;/g,'&');
const set=()=>{const s=new Set();return{add:(...c)=>c.forEach(x=>s.add(x)),remove:(...c)=>c.forEach(x=>s.delete(x)),contains:c=>s.has(c)}};
const screens=[...html.matchAll(/<section id="(s\d+)" class="s( start)?"[\s\S]*?<\/section>/g)].map(m=>{
  const sc={id:m[1],start:!!m[2],classList:set(),style:{setProperty(){},removeProperty(){}},getBoundingClientRect:()=>({top:0,left:0,right:100,bottom:100})};
  sc.links=[...m[0].matchAll(/<a ([^>]*)>/g)].map(a=>{
    const at=k=>{const r=new RegExp('\\s'+k+'="([^"]*)"').exec(' '+a[1]);return r?unescape(r[1]):undefined};
    const el={href:at('href'),target:at('target')||'',dataset:{t:at('data-t'),r:at('data-r')},key:at('data-key')};
    el.hash=el.href.startsWith('#')?el.href:'';
    const screenLink=s=>s==='a[href^="#s"]'||s==='[href^="#s"]';
    el.closest=s=>s==='a'||(screenLink(s)&&el.href.startsWith('#s'))?el:null;
    el.matches=s=>screenLink(s)&&el.href.startsWith('#s');
    el.click=()=>{let no=false;if(docClick)docClick({target:el,preventDefault:()=>no=true});
      if(!no){if(el.href.startsWith('javascript:'))new Function('history',el.href.slice(11))(hist);else if(el.href.startsWith('#'))loc.hash=el.href;else opened.push(el.href)}flush()};
    return el});
  sc.querySelector=s=>{if(s==='.m')return{};const k=/^a\[data-key="(.*)"\]$/.exec(s);return k?sc.links.find(l=>l.key===k[1].replace(/\\(.)/g,'$1'))||null:null};
  sc.querySelectorAll=()=>[];
  return sc});
const bodyClasses=new Set();
const document={body:{offsetWidth:0,classList:{add:(...c)=>c.forEach(x=>{bodyClasses.add(x);if(/^t\d+$/.test(x))played.push(x)}),remove:(...c)=>c.forEach(x=>bodyClasses.delete(x))}},
  querySelector:s=>s==='.s:target'?screens.find(x=>'#'+x.id===loc.h)||null:s==='.start'?screens.find(x=>x.start)||null:null,
  querySelectorAll:()=>[],addEventListener:(t,f)=>{if(t==='click')docClick=f},hasFocus:()=>true,documentElement:{addEventListener(){}}};
const env={document,history:hist,location:loc,matchMedia:()=>({matches:false}),addEventListener:(t,f)=>{win[t]=f},getComputedStyle:()=>({transitionDuration:'0s'}),
  setTimeout:()=>0,clearTimeout(){},CSS:{escape:s=>s.replace(/["\\]/g,'\\$&')},navigator:{},requestAnimationFrame(){},performance:{now:()=>0},open:()=>null};
new Function(...Object.keys(env),js)(...Object.values(env));
const shown=[];
for(const p of presses){if(win.keydown)win.keydown({key:p.key,code:p.code,repeat:false,isComposing:false,ctrlKey:!!p.ctrl,altKey:!!p.alt,shiftKey:!!p.shift,metaKey:!!p.meta,preventDefault(){}});flush();
  shown.push((document.querySelector('.s:target')||document.querySelector('.start')).id)}
console.log(JSON.stringify({shown,played,opened}));
"##;

/// The page's script run on `presses` (see [`PLAYER_JS`]), or None without Node.
fn play_keys(html: &str, presses: Value) -> Option<Value> {
    if !std::process::Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("node not found: key playback not checked");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("figcraft-proto-html-keys-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (page, keys, player) = (dir.join("page.html"), dir.join("keys.json"), dir.join("player.js"));
    std::fs::write(&page, html).unwrap();
    std::fs::write(&keys, presses.to_string()).unwrap();
    std::fs::write(&player, PLAYER_JS).unwrap();
    let out = std::process::Command::new("node").arg(&player).arg(&page).arg(&keys).output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

/// Four screens with key links: Right pushes from the first to the second, `[` (recorded as
/// OpenBracket) goes from the first to the third, Ctrl+M on the first opens a web link, Shift+Plus
/// dissolves from the second to the third, Space on the third goes back, and K on the fourth (never
/// shown) goes to the second.
fn key_prototype() -> String {
    let mut s = Session::new();
    let mut f = Vec::new();
    for x in [0, 200, 400, 600] {
        f.push(idv(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 100, "height": 200}))));
    }
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": f[0], "trigger": {"type": "keyPress", "key": "Right"}, "dest": f[1], "transition": {"type": "push", "direction": "left"}}),
    );
    key(&mut s, f[0], "OpenBracket", json!({"type": "navigate", "dest": f[2]}));
    key(&mut s, f[0], "Ctrl+M", json!({"type": "openUrl", "url": "https://example.com/?a=1&b=2"}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": f[1], "trigger": {"type": "keyPress", "key": "Shift+Plus"}, "dest": f[2], "transition": {"type": "dissolve"}}),
    );
    key(&mut s, f[2], "Space", json!({"type": "back"}));
    // A key of a screen that isn't shown does nothing.
    key(&mut s, f[3], "K", json!({"type": "navigate", "dest": f[1]}));
    html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})))
}

/// The keys pressed on [`key_prototype`], and the screen shown after each.
fn key_presses() -> (Value, Value) {
    let presses = json!([
        {"key": "k", "code": "KeyK"},
        {"key": " ", "code": "Space"},
        {"key": "[", "code": "BracketLeft"},
        {"key": " ", "code": "Space"},
        {"key": "ArrowRight", "code": "ArrowRight", "shift": true},
        {"key": "ArrowRight", "code": "ArrowRight"},
        {"key": "+", "code": "Equal"},
        {"key": "+", "code": "Equal", "shift": true},
        {"key": " ", "code": "Space"},
        {"key": " ", "code": "Space"},
        {"key": "ArrowLeft", "code": "ArrowLeft"},
    ]);
    // K and Space belong to other screens; [ goes by its place; Space goes back; modifiers must match.
    (presses, json!(["s0", "s0", "s2", "s0", "s0", "s1", "s1", "s2", "s1", "s1", "s1"]))
}

/// The transition classes [`key_presses`] play: the push forward, the dissolve forward and back.
fn key_transitions(html: &str) -> Value {
    let push = class_of(screen(html, 0), "t").unwrap();
    let fade = class_of(screen(html, 1), "t").unwrap();
    json!([&push[1..], &fade[1..], &fade[1..]])
}

#[test]
fn pressing_a_key_plays_the_shown_screens_link() {
    let html = key_prototype();
    let (presses, shown) = key_presses();
    let Some(r) = play_keys(&html, presses) else { return };
    assert_eq!(r["shown"], shown, "{r}");
    assert_eq!(r["played"], key_transitions(&html), "{r}");

    // Ctrl+M on the first screen opens its web link.
    let Some(r) = play_keys(&html, json!([{"key": "m", "code": "KeyM", "ctrl": true}])) else { return };
    assert_eq!((r["shown"].clone(), r["opened"].clone()), (json!(["s0"]), json!(["https://example.com/?a=1&b=2"])), "{r}");
}

/// A Chromium-based browser to run exported pages in: `FIGCRAFT_BROWSER`, else Edge or Chrome
/// where they install.
fn browser() -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};
    if let Ok(p) = std::env::var("FIGCRAFT_BROWSER") {
        return Some(p.into());
    }
    // Under coverage instrumentation (cargo llvm-cov sets this) the shared runners' browsers are
    // left alone: they take part only when named.
    if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
        return None;
    }
    let mut found: Vec<PathBuf> = Vec::new();
    let mut roots: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(|v| std::env::var(v).ok()).collect();
    if cfg!(windows) {
        roots.extend([r"C:\Program Files".to_string(), r"C:\Program Files (x86)".to_string()]);
    }
    for d in roots {
        found.push(Path::new(&d).join("Microsoft").join("Edge").join("Application").join("msedge.exe"));
        found.push(Path::new(&d).join("Google").join("Chrome").join("Application").join("chrome.exe"));
    }
    found.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
    found.push("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".into());
    for d in ["/usr/bin", "/usr/local/bin", "/snap/bin"] {
        // Real browser binaries first: `chromium-browser` is often a stub that asks for a snap.
        for n in ["google-chrome", "google-chrome-stable", "microsoft-edge", "chromium", "chromium-browser"] {
            found.push(Path::new(d).join(n));
        }
    }
    found.into_iter().find(|p| p.is_file())
}

/// Presses the keys of `presses` in a real headless browser on the page `html`, as key events the
/// page hears, waiting for each screen change and transition to end. Answers the screens displayed
/// after each press (by the page's own CSS) and the transition classes played, or None without a
/// browser.
fn play_keys_in_browser(html: &str, presses: &Value) -> Option<Value> {
    let Some(browser) = browser() else {
        eprintln!("no Chromium-based browser found (set FIGCRAFT_BROWSER): browser playback not checked");
        return None;
    };
    let driver = format!(
        "<script>(async()=>{{const w=ms=>new Promise(r=>setTimeout(r,ms)),shown=[],played=[];let before=new Set();\
         new MutationObserver(()=>{{const now=new Set(document.body.classList);for(const c of now)if(/^t\\d+$/.test(c)&&!before.has(c))played.push(c);before=now}})\
         .observe(document.body,{{attributes:true,attributeFilter:['class']}});await w(200);\
         for(const p of {presses}){{document.dispatchEvent(new KeyboardEvent('keydown',{{key:p.key,code:p.code,shiftKey:!!p.shift,ctrlKey:!!p.ctrl,bubbles:true,cancelable:true}}));await w(900);\
         shown.push([...document.querySelectorAll('section.s')].filter(s=>getComputedStyle(s).display!=='none').map(s=>s.id).join(','))}}\
         const o=document.createElement('pre');o.id='keys-result';o.textContent=JSON.stringify({{shown,played,reduce:matchMedia('(prefers-reduced-motion: reduce)').matches}});document.body.append(o)}})()</script></body>"
    );
    let dir = std::env::temp_dir().join(format!("figcraft-proto-html-browser-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("page.html");
    std::fs::write(&page, html.replace("</body>", &driver)).unwrap();
    let url = format!("file:///{}", page.to_string_lossy().replace('\\', "/").trim_start_matches('/'));
    let mut cmd = std::process::Command::new(&browser);
    // Linux build machines often can't start the browser's sandbox (no user namespaces, or as
    // root); the page is the test's own.
    if cfg!(target_os = "linux") {
        cmd.arg("--no-sandbox");
    }
    let mut child = cmd
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--virtual-time-budget=30000",
            // The system's "reduce motion" setting would skip the transitions under test.
            "--force-prefers-no-reduced-motion",
        ])
        .arg(format!("--user-data-dir={}", dir.join("profile").display()))
        .args(["--dump-dom", &url])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    // Read on a thread: the browser's helper processes can keep the pipe open after it is stopped.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        let _ = tx.send(s);
    });
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > std::time::Duration::from_secs(90) {
            let _ = child.kill();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let dom = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    // A browser that couldn't start or load the page is like none at all; one that loaded it and
    // gave no result is a failure.
    if !dom.contains("<section id=\"s0\"") {
        eprintln!("{} didn't load the page: browser playback not checked", browser.display());
        return None;
    }
    let at = dom.find("<pre id=\"keys-result\">").unwrap_or_else(|| panic!("{} gave no result: {dom}", browser.display())) + 22;
    let text = &dom[at..at + dom[at..].find("</pre>").unwrap()];
    let text = text.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    Some(serde_json::from_str(&text).unwrap())
}

#[test]
fn pressing_a_key_plays_the_shown_screens_link_in_a_browser() {
    let html = key_prototype();
    let (presses, shown) = key_presses();
    let Some(r) = play_keys_in_browser(&html, &presses) else { return };
    assert_eq!(r["shown"], shown, "only the screen shown is displayed, after each key: {r}");
    // A browser that still asks for reduced motion gets instant changes, as the page means to.
    let played = if r["reduce"] == true { json!([]) } else { key_transitions(&html) };
    assert_eq!(r["played"], played, "{r}");
}

#[test]
fn controller_buttons_play_through_the_gamepad_api() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    key(&mut s, a, "gamepad a", json!({"type": "navigate", "dest": b}));
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    assert!(screen(&html, 0).contains("<a href=\"#s1\" hidden data-key=\"gamepad a\"></a>"), "{}", screen(&html, 0));
    assert!(html.contains("const G=[\"gamepad a\",\"gamepad b\","), "buttons by their standard-layout index");
    assert!(html.contains("navigator.getGamepads") && html.contains("g.mapping!=='standard'") && html.contains("!w[i]"), "{html}");
    assert!(!r["warnings"].to_string().contains("Key/Gamepad"), "{}", r["warnings"]);

    // A page without key or controller links has neither script.
    ex(&mut s, "proto.interaction.remove", json!({"id": a, "index": 0}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    assert!(!html.contains("addEventListener('keydown'") && !html.contains("getGamepads"));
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
    for w in ["after its first", "delays"] {
        assert!(warnings.contains(w), "{w}: {warnings}");
    }
    assert!(!warnings.contains("section"), "section links are played: {warnings}");
}

#[test]
fn section_links_reopen_the_screen_shown_last_in_the_section() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Home"})));
    let one = idv(&ex(&mut s, "frame.create", json!({"x": 1000, "y": 0, "width": 100, "height": 100, "name": "One"})));
    let two = idv(&ex(&mut s, "frame.create", json!({"x": 1200, "y": 0, "width": 100, "height": 100, "name": "Two"})));
    let section = idv(&ex(&mut s, "node.create", json!({"type": "section", "x": 900, "y": -100, "width": 500, "height": 400})));
    ex(&mut s, "node.reparent", json!({"ids": [one, two], "parent": section}));
    let link = |s: &mut Session, parent, name: &str, dest| {
        let id = idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": parent, "name": name})));
        ex(s, "proto.interaction.add", json!({"id": id, "action": {"type": "navigate", "dest": dest}}));
    };
    link(&mut s, home, "To section", section);
    link(&mut s, home, "To one", one);
    link(&mut s, one, "Next", two);
    link(&mut s, two, "Home", home);
    ex(&mut s, "proto.flow.add", json!({"start": home}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 3);
    assert!(!r["warnings"].to_string().contains("section"), "{}", r["warnings"]);
    let html = html_of(&r);

    let id = |name: &str| format!("s{}", (0..3).find(|i| screen(&html, *i).contains(&format!("aria-label=\"{name}\""))).unwrap());
    let (h, o, t) = (id("Home"), id("One"), id("Two"));

    // Played: the section opens its first frame, then the one shown last in it; a link to one of
    // the section's frames still opens that frame.
    let scenario = format!(
        "tap('{h}', 'To section'); step(10, 'first'); tap('{o}', 'Next'); step(20, 'second'); tap('{t}', 'Home'); step(30, 'home'); \
         tap('{h}', 'To section'); step(40, 'again'); tap('{t}', 'Home'); step(50, 'homeAgain'); tap('{h}', 'To one'); step(60, 'toOne');"
    );
    let Some(r) = play(&html, &scenario) else { return };
    for (step, shown) in [("first", &o), ("second", &t), ("home", &h), ("again", &t), ("homeAgain", &h), ("toOne", &o)] {
        assert_eq!(r[step]["hash"], format!("#{shown}"), "{step}: {r}");
    }
}

#[test]
fn hovering_over_a_section_link_shows_the_screen_shown_last_in_it() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Home"})));
    let one = idv(&ex(&mut s, "frame.create", json!({"x": 1000, "y": 0, "width": 100, "height": 100, "name": "One"})));
    let two = idv(&ex(&mut s, "frame.create", json!({"x": 1200, "y": 0, "width": 100, "height": 100, "name": "Two"})));
    let section = idv(&ex(&mut s, "node.create", json!({"type": "section", "x": 900, "y": -100, "width": 500, "height": 400})));
    ex(&mut s, "node.reparent", json!({"ids": [one, two], "parent": section}));
    let link = |s: &mut Session, parent, (x, y): (i64, i64), name: &str, trigger: &str, dest| {
        let id = idv(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": 20, "height": 20, "parent": parent, "name": name})));
        ex(s, "proto.interaction.add", json!({"id": id, "trigger": {"type": trigger}, "action": {"type": "navigate", "dest": dest}}));
    };
    link(&mut s, home, (0, 0), "To section", "onClick", section);
    link(&mut s, home, (50, 0), "Peek two", "onHover", two);
    link(&mut s, home, (50, 50), "Peek section", "onHover", section);
    link(&mut s, two, (0, 0), "Home", "onClick", home);
    ex(&mut s, "proto.flow.add", json!({"start": home}));

    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let id = |name: &str| format!("s{}", (0..3).find(|i| screen(&html, *i).contains(&format!("aria-label=\"{name}\""))).unwrap());
    let (h, t) = (id("Home"), id("Two"));
    assert!(screen(&html, h[1..].parse().unwrap()).contains("data-hover-g=\"0\""), "the hover link names its section");

    // A screen a hover shows counts as shown in its section, as in the player; a hover to the
    // section then shows the screen shown last in it, not its first.
    let scenario = format!(
        "point('{h}', 'Peek two'); step(10, 'peek'); point(); step(20, 'left'); tap('{h}', 'To section'); step(30, 'section'); \
         tap('{t}', 'Home'); step(40, 'home'); point('{h}', 'Peek section'); step(50, 'hover');"
    );
    let Some(r) = play(&html, &scenario) else { return };
    assert_eq!(r["peek"]["hover"], t, "{r}");
    assert_eq!(r["left"]["hover"], Value::Null, "{r}");
    assert_eq!(r["section"]["hash"], format!("#{t}"), "the hover screen is the section's last shown: {r}");
    assert_eq!(r["home"]["hash"], format!("#{h}"), "{r}");
    assert_eq!(r["hover"]["hover"], t, "hovering the section link shows its last shown screen: {r}");
}

/// A 100 by 100 frame whose content reaches 300 down, with a link at the bottom and a fixed header.
fn tall_content(s: &mut Session) -> figcraft_doc::NodeId {
    let a = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Feed"})));
    let b = idv(&ex(s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 300, "parent": a}));
    let go = idv(&ex(s, "shape.rectangle", json!({"x": 10, "y": 250, "width": 20, "height": 30, "parent": a})));
    ex(s, "proto.interaction.add", json!({"id": go, "dest": b, "transition": {"type": "push", "direction": "left"}}));
    let header = idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 10, "parent": a})));
    ex(s, "node.set", json!({"ids": [header], "props": {"scrollPosition": "fixed"}}));
    a
}

#[test]
fn a_vertically_scrolling_frame_scrolls_in_a_box_with_its_links() {
    let mut s = Session::new();
    let a = tall_content(&mut s);
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"overflow": "vertical"}}));
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let feed = screen(&html, 0);
    assert!(
        feed.contains("style=\"width:min(100.00px,100vw,calc(100vh*100.00/100.00));aspect-ratio:100.00/100.00\""),
        "the screen keeps the frame's size: {feed}"
    );
    assert!(
        feed.contains("<div class=\"v m\" tabindex=\"0\" role=\"region\" aria-label=\"Feed\" style=\"overflow:hidden auto\">"),
        "a scroll container, vertical only, that keyboards can focus: {feed}"
    );
    assert!(feed.contains("<div class=\"c\" style=\"width:100%;aspect-ratio:100.00/300.00\"><img"), "the content is as tall as what scrolls: {feed}");
    // The link sits in the content, at its place in it, so it scrolls with the image.
    let link = &feed[feed.find("<a href=\"#s1\"").unwrap()..];
    assert!(link.contains("left:10.000%;top:83.333%;width:20.000%;height:10.000%"), "{link}");
    assert!(feed.find("<a ").unwrap() > feed.find("class=\"c\"").unwrap() && feed.ends_with("</a></div></div>"), "{feed}");
    // Transitions move the scroll container, keeping its scroll position.
    let push = class_of(feed, "t").unwrap();
    assert!(style(&html).contains(&format!("{push} .out .m{{transform:translate(-100%,0%)}}")), "{}", style(&html));
    assert!(style(&html).contains(".v{width:100%;height:100%}") && style(&html).contains(".v:focus-visible{outline:"), "{}", style(&html));
    assert!(!style(&html).contains("scrollbar"), "the browser's scrollbars stay: {}", style(&html));
    assert!(screen(&html, 1).contains("<img alt=\"Frame") && screen(&html, 1).contains("\" class=\"m\">"), "{}", screen(&html, 1));
    let warnings = r["warnings"].to_string();
    assert!(warnings.contains("fixed and sticky layers"), "{warnings}");
    assert!(!warnings.contains("scrolling"), "{warnings}");
}

#[test]
fn a_frame_set_to_no_scrolling_exports_without_a_scroll_container() {
    let mut s = Session::new();
    tall_content(&mut s);
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let feed = screen(&html, 0);
    assert!(!html.contains("class=\"v") && !html.contains("class=\"c\""), "{feed}");
    assert!(feed.contains("aspect-ratio:100.00/100.00\"><img alt=\"Feed\"") && feed.contains("\" class=\"m\">"), "{feed}");
    assert!(!feed.contains("<a href"), "the link past the frame's edge is clipped away: {feed}");
    assert!(!r["warnings"].to_string().contains("fixed and sticky"), "{}", r["warnings"]);
}

#[test]
fn a_horizontally_scrolling_frame_fits_its_height_to_the_box() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Row"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 300, "height": 100, "parent": a}));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 250, "y": 80, "width": 30, "height": 20, "parent": a})));
    ex(&mut s, "proto.interaction.add", json!({"id": go, "dest": b}));
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"overflow": "horizontal"}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let row = screen(&html, 0);
    assert!(row.contains("aspect-ratio:100.00/100.00\"><div class=\"v m\""), "{row}");
    assert!(row.contains("style=\"overflow:auto hidden\">"), "sideways only: {row}");
    // Sized by the box's height, a horizontal scrollbar shrinks the content instead of hiding
    // its bottom (and the link there) on the axis that can't scroll.
    assert!(row.contains("<div class=\"c\" style=\"height:100%;aspect-ratio:300.00/100.00\"><img"), "{row}");
    assert!(row.contains("left:83.333%;top:80.000%;width:10.000%;height:20.000%"), "{row}");
}

#[test]
fn links_of_a_frame_that_does_not_clip_stay_inside_its_image() {
    let mut s = Session::new();
    let a = tall_content(&mut s);
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"overflow": "vertical", "clip": false}}));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 100, "height": 100})));
    // One link hangs past the right edge (the frame scrolls only vertically), one lies wholly past it.
    let half = idv(&ex(&mut s, "shape.rectangle", json!({"x": 80, "y": 30, "width": 100, "height": 30, "parent": a})));
    let out = idv(&ex(&mut s, "shape.rectangle", json!({"x": 150, "y": 60, "width": 40, "height": 30, "parent": a})));
    for id in [half, out] {
        ex(&mut s, "proto.interaction.add", json!({"id": id, "dest": b}));
    }
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let feed = screen(&html, 0);
    assert!(feed.contains("<div class=\"c\" style=\"width:100%;aspect-ratio:100.00/300.00\">"), "{feed}");
    assert!(feed.contains("left:80.000%;top:10.000%;width:20.000%;height:10.000%"), "cut to the image: {feed}");
    assert_eq!(feed.matches("<a href=\"#s2\"").count(), 1, "the link past the image is dropped: {feed}");
    for (at, _) in feed.match_indices("style=\"left:") {
        let at = at + "style=\"".len();
        let rest = &feed[at..at + feed[at..].find('"').unwrap()];
        let n = |key: &str| -> f64 {
            let i = rest.find(key).unwrap() + key.len();
            rest[i..i + rest[i..].find('%').unwrap()].parse().unwrap()
        };
        assert!(n("left:") >= 0.0 && n("left:") + n("width:") <= 100.0 + 1e-9, "{rest}");
        assert!(n("top:") >= 0.0 && n("top:") + n("height:") <= 100.0 + 1e-9, "{rest}");
    }
}

#[test]
fn a_frame_bigger_than_the_device_scrolls_through_its_whole_size() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 393, "height": 1704})));
    let inner = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "parent": a})));
    ex(&mut s, "proto.settings", json!({"device": "iPhone 16"}));
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let feed = screen(&html_of(&r), 0).to_string();
    assert!(feed.contains("aspect-ratio:393.00/852.00\"><div class=\"v m\" tabindex=\"0\""), "the device's screen shows: {feed}");
    assert!(feed.contains("style=\"overflow:hidden auto\">"), "{feed}");
    assert!(feed.contains("<div class=\"c\" style=\"width:100%;aspect-ratio:393.00/1704.00\">"), "{feed}");
    assert!(!r["warnings"].to_string().contains("scrolling"), "{}", r["warnings"]);

    // A frame that fits the screen doesn't scroll; one that scrolls inside a screen is reported.
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"height": 800}}));
    ex(&mut s, "node.set", json!({"ids": [inner], "props": {"overflow": "both"}}));
    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert!(!html_of(&r).contains("class=\"v"));
    assert!(r["warnings"].to_string().contains("scrolling inside screens"), "{}", r["warnings"]);
}

#[test]
fn after_delays_follow_their_link_once_the_screen_has_shown() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200, "name": "Splash"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200, "name": "Home"})));
    let inner = idv(&ex(&mut s, "shape.rectangle", json!({"x": 210, "y": 10, "width": 20, "height": 20, "parent": b})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": a, "trigger": {"type": "afterDelay", "ms": 1500}, "action": {"type": "navigate", "dest": b}, "transition": {"type": "dissolve"}}),
    );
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
    assert!(splash.contains("<a hidden data-after=\"1500\" href=\"#s1\">"), "the delay's link changes screens instantly: {splash}");
    assert!(r["warnings"].to_string().contains("transitions after a delay"), "{}", r["warnings"]);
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
/// clicks a layer's link, `point(screen, layer)` moves the mouse onto it (`point()` out of the
/// window) and `hover` notes the hover screen shown, `away(ms)` leaves the page until `ms` and comes back to it. `played`
/// lists the transition classes that played (only with `MOTION`).
const PAGE_HARNESS: &str = r##"
const fs = require('fs');
const html = fs.readFileSync(process.argv[process.argv.length - 1], 'utf8');
let now = 0, seq = 0, timers = [];
const setTimeout = (f, d) => { d = +d; if (!(d <= 2147483647)) d = 1; const id = ++seq; timers.push({ id, at: now + Math.max(d, 0), f }); return id; };
const clearTimeout = id => { timers = timers.filter(x => x.id !== id); };
const advance = to => { for (;;) { timers.sort((a, b) => a.at - b.at || a.id - b.id); const n = timers[0]; if (!n || n.at > to) break; timers.shift(); now = n.at; n.f(); } now = to; };
const hashListeners = [], clicks = [], moves = [], visits = [], opened = [], played = [];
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
for (const m of html.matchAll(/<section id="(s\d+)" class="([^"]*)"(?: data-g="([^"]*)")?[^>]*>([\s\S]*?)<\/section>/g)) {
  const cls = new Set(m[2].split(' '));
  const s = {
    id: m[1], classList: { contains: c => cls.has(c), add: c => cls.add(c), remove: c => cls.delete(c) }, anchors: [], dataset: { g: m[3] },
    // Each screen fills a 100 by 100 window.
    getBoundingClientRect: () => ({ top: 0, right: 100, bottom: 100, left: 0 }), style: { setProperty() {}, removeProperty() {} },
    querySelector: sel => (sel === '.v' ? null : {}),
  };
  for (const am of m[4].matchAll(/<a ([^>]*)>([^<]*)<\/a>/g)) {
    const at = {};
    for (const x of am[1].matchAll(/([\w-]+)(?:="([^"]*)")?/g)) at[x[1]] = x[2] ?? '';
    const href = at.href || '';
    const pc = n => +((at.style || '').match(new RegExp(n + ':([\\d.]+)%')) || [0, 0])[1];
    const dataset = {};
    for (const k in at) if (k.startsWith('data-')) dataset[k.slice(5).replace(/-(\w)/g, (_, c) => c.toUpperCase())] = at[k];
    const a = {
      getBoundingClientRect: () => ({ left: pc('left'), top: pc('top'), right: pc('left') + pc('width'), bottom: pc('top') + pc('height') }),
      text: am[2], label: at['aria-label'], href: href.startsWith('#') ? 'file:///p.html' + href : href, hash: href.startsWith('#') ? href : '',
      target: at.target || '', hidden: 'hidden' in at, className: '', dataset,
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
  s.querySelectorAll = sel =>
    sel === 'a[data-after]' ? s.anchors.filter(a => a.dataset.after !== undefined) : sel === 'a:not([data-after])' ? s.anchors.filter(a => a.dataset.after === undefined) : [];
  sections.push(s);
}
const all = () => sections.flatMap(s => s.anchors);
const document = {
  addEventListener: (k, f) => { if (k === 'click') clicks.push(f); else if (k === 'pointermove') moves.push(f); },
  documentElement: { addEventListener() {} },
  getElementById: id => sections.find(s => s.id === id) || null,
  querySelector: sel =>
    sel === '.start' ? sections.find(s => s.classList.contains('start')) : sel === '.s:target' ? sections.find(s => '#' + s.id === location.hash) || null
    : sections.find(s => '#' + s.id === sel) || null,
  // `h` marks a hover screen, no transition.
  body: { classList: { add: c => { if (c !== 'h') played.push(c); }, remove() {} }, offsetWidth: 0 },
  querySelectorAll: sel => (sel === '.late' ? all().filter(a => a.className === 'late') : []),
};
const open = u => { opened.push(u); return null; };
const performance = { now: () => now };
const pageListeners = { pagehide: [], pageshow: [] };
const addEventListener = (k, f) => { if (k === 'hashchange') hashListeners.push(f); else if (pageListeners[k]) pageListeners[k].push(f); };
const a = html.indexOf('<script>') + 8;
// Unless the test asks for motion, the viewer asks for reduced motion and no transition plays.
const matchMedia = () => ({ matches: !MOTION });
const getComputedStyle = () => ({ transitionDuration: '0.3s' });
new Function('document', 'location', 'history', 'performance', 'setTimeout', 'clearTimeout', 'open', 'addEventListener', 'matchMedia', 'getComputedStyle', html.slice(a, html.indexOf('</' + 'script>', a)))(
  document, location, history, performance, setTimeout, clearTimeout, open, addEventListener, matchMedia, getComputedStyle);
const out = {};
const snap = k => { out[k] = { hash: location.hash, hover: (sections.find(s => s.classList.contains('hov')) || {}).id ?? null, visits: visits.slice(), played: played.slice(), opened: opened.slice(), shown: all().filter(a => !a.hidden && a.className === 'late').map(a => a.text) }; };
const step = (to, k) => { advance(to); snap(k); };
const tap = (id, label) => { sections.find(s => s.id === id).anchors.find(a => a.label === label).click(); };
// The mouse moves to the middle of a layer's hotspot, or out of the window without `id`.
const point = (id, label) => {
  const r = id ? sections.find(s => s.id === id).anchors.find(a => a.label === label).getBoundingClientRect() : { left: -10, right: -10, top: -10, bottom: -10 };
  moves.forEach(f => f({ pointerType: 'mouse', clientX: (r.left + r.right) / 2, clientY: (r.top + r.bottom) / 2 }));
};
// The tab leaves for another page until `to`, then the browser brings this one back from its
// cache: the page's timers stand still meanwhile, and those still set run on return.
const away = to => { pageListeners.pagehide.forEach(f => f({ persisted: true })); out.timersWhileAway = timers.length; now = to; pageListeners.pageshow.forEach(f => f({ persisted: true })); };
"##;

/// What the page's script did in `scenario` (see `PAGE_HARNESS`), or `None` without Node.js.
fn play(html: &str, scenario: &str) -> Option<Value> {
    play_with(html, scenario, false)
}

/// `play`, with transitions playing when `motion` is on.
fn play_with(html: &str, scenario: &str, motion: bool) -> Option<Value> {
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
    let script = format!("const MOTION = {motion};{PAGE_HARNESS}{scenario}\nconsole.log(JSON.stringify(out));\n");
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

    assert_eq!(r["timersWhileAway"], 0, "leaving the page cancels the delay");
    assert_eq!(r["returned"]["hash"], "", "the delay didn't run out while the viewer was away");
    assert_eq!(r["beforeDue"]["hash"], "", "it counts from the return");
    assert_eq!(r["due"]["hash"], "#s2");
}

/// The `<style>` of the page.
fn style(html: &str) -> &str {
    let at = html.find("<style>").unwrap();
    &html[at..at + html[at..].find("</style>").unwrap()]
}

/// The selector of the `data-{attr}` transition class of the first link in `screen`.
fn class_of(screen: &str, attr: &str) -> Option<String> {
    let at = screen.find(&format!("data-{attr}=\"")).map(|i| i + attr.len() + 7)?;
    Some(format!(".t{}", &screen[at..at + screen[at..].find('"').unwrap()]))
}

#[test]
fn navigate_transitions_play_as_css_and_back_plays_them_reversed() {
    let mut s = Session::new();
    let mut frames = Vec::new();
    for x in [0, 200, 400, 600] {
        frames.push(idv(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 100, "height": 200}))));
    }
    let hot: Vec<_> =
        frames.iter().map(|f| idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": f})))).collect();
    let push = json!({"type": "push", "direction": "left"});
    ex(&mut s, "proto.interaction.add", json!({"id": hot[0], "dest": frames[1], "transition": push, "durationMs": 450, "easing": "easeIn"}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": hot[1], "dest": frames[2], "transition": {"type": "slideOut", "direction": "top"}, "durationMs": 200, "easing": "linear"}),
    );
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": hot[2], "dest": frames[3], "transition": {"type": "smartAnimate"}, "easing": {"customBezier": {"x1": 0.1, "y1": 0.2, "x2": 0.3, "y2": 1.4}}}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": hot[3], "dest": frames[0]}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let css = style(&html);

    // Push left: the next screen comes from the right, the current one leaves to the left.
    let (push, push_back) = (class_of(screen(&html, 0), "t").unwrap(), class_of(screen(&html, 0), "r").unwrap());
    assert_ne!(push, push_back);
    let ease_in = "cubic-bezier(0.32,0,0.67,0)";
    for rule in [
        format!("{push}:not(.from) .in .m,{push}:not(.from) .out .m{{transition:transform 0.45s {ease_in},opacity 0.45s {ease_in}}}"),
        format!("{push}.from .in .m{{transform:translate(100%,0%)}}"),
        format!("{push} .out .m{{transform:translate(-100%,0%)}}{push}.from .out .m{{transform:none}}"),
        // Back plays the push the other way, as long and with the same easing.
        format!("{push_back}:not(.from) .in .m,{push_back}:not(.from) .out .m{{transition:transform 0.45s {ease_in}"),
        format!("{push_back}.from .in .m{{transform:translate(-100%,0%)}}"),
        format!("{push_back} .out .m{{transform:translate(100%,0%)}}"),
    ] {
        assert!(css.contains(&rule), "{rule}\n{css}");
    }

    // Slide out up: the current screen leaves upward on top, the next one rises 30% under it.
    let (slide, slide_back) = (class_of(screen(&html, 1), "t").unwrap(), class_of(screen(&html, 1), "r").unwrap());
    for rule in [
        format!("transition:transform 0.2s linear,opacity 0.2s linear}}{slide}.from .in .m{{transform:translate(0%,30%)}}"),
        format!("{slide} .out .m{{transform:translate(0%,-100%)}}"),
        format!("{slide} .out{{z-index:2}}"),
        // Reversed it is a slide in down: the screen shown comes down over the one left.
        format!("{slide_back}.from .in .m{{transform:translate(0%,-100%)}}"),
        format!("{slide_back} .out .m{{transform:translate(0%,30%)}}"),
    ] {
        assert!(css.contains(&rule), "{rule}\n{css}");
    }
    assert!(!css.contains(&format!("{slide_back} .out{{z-index")), "the slide in draws the screen shown on top");

    // Smart animate dissolves, the same both ways, and says so.
    let fade = class_of(screen(&html, 2), "t").unwrap();
    assert_eq!(class_of(screen(&html, 2), "r"), Some(fade.clone()), "a dissolve back is the same class");
    assert!(
        css.contains(&format!("{fade}:not(.from) .in .m,{fade}:not(.from) .out .m{{transition:transform 0.3s cubic-bezier(0.1,0.2,0.3,1.4)")),
        "{css}"
    );
    assert!(css.contains(&format!("{fade}.from .in .m{{transform:translate(0%,0%);opacity:0}}")), "{css}");
    assert!(r["warnings"].to_string().contains("smart animate (plays as dissolve)"), "{}", r["warnings"]);

    // Instant links carry no transition; no transition is reported as left out.
    assert_eq!((class_of(screen(&html, 3), "t"), class_of(screen(&html, 3), "r")), (None, None));
    assert!(!r["warnings"].to_string().contains("transitions"), "{}", r["warnings"]);
    // The script plays the reached entry's transition forward and the left entry's reverse back.
    assert!(
        html.contains("history.replaceState({i:st.i+1,t:m.t,r:m.r},'')")
            && html.contains("go(back?'back':a.hash,0,a.dataset)")
            && html.contains("n.i<st.i?st.r")
    );
    // While a transition plays, neither screen's hotspots can be clicked or focused; the classes
    // that hide them go when it ends or is cut short.
    assert!(css.contains(".s.in a,.s.out a{visibility:hidden;pointer-events:none}"), "{css}");
    assert!(html.contains("if(end)end();") && html.contains("f.classList.remove('out');t.classList.remove('in')"));
}

#[test]
fn screens_of_different_sizes_move_inside_the_screen_shown() {
    let mut s = Session::new();
    let narrow = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let wide = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 400, "height": 300})));
    let to_wide = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": narrow})));
    let to_narrow = idv(&ex(&mut s, "shape.rectangle", json!({"x": 210, "y": 10, "width": 20, "height": 20, "parent": wide})));
    ex(&mut s, "proto.interaction.add", json!({"id": to_wide, "dest": wide, "transition": {"type": "push", "direction": "left"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": to_narrow, "dest": narrow, "transition": {"type": "dissolve"}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let css = style(&html);

    // Forward (narrow to wide) and back (wide to narrow) both clip to the box of the screen shown:
    // it clips its own image, and the screen left is cut to that box, not to its own.
    assert!(css.contains(".s.in{overflow:hidden;z-index:1}"), "{css}");
    assert!(css.contains("pointer-events:none;clip-path:var(--clip,none)}"), "{css}");
    assert!(!css.contains(".s.out{overflow") && !css.contains(".s.in,.s.out{overflow"), "the screen left is not cut to its own box: {css}");
    assert!(
        html.contains("const a=t.getBoundingClientRect(),o=f.getBoundingClientRect();f.style.setProperty('--clip',`inset(${a.top-o.top}px ${o.right-a.right}px ${o.bottom-a.bottom}px ${a.left-o.left}px)`)"),
        "the clip is the shown screen's box, measured from the screen left (negative where it is bigger)"
    );
    assert!(html.contains("f.style.removeProperty('--clip')"), "the clip goes when the transition ends");
    let (push, push_back) = (class_of(screen(&html, 0), "t").unwrap(), class_of(screen(&html, 0), "r").unwrap());
    assert!(!css.contains(&format!("{push} .s.out{{clip-path:none}}")) && !css.contains(&format!("{push_back} .s.out{{clip-path:none}}")));
    // A dissolve shows both screens whole.
    let fade = class_of(screen(&html, 1), "t").unwrap();
    assert!(css.contains(&format!("{fade} .s.out{{clip-path:none}}")), "{css}");
}

#[test]
fn custom_curves_keep_the_presenters_limits() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})));
    let easing = json!({"customBezier": {"x1": -0.5, "y1": -40, "x2": 1.5, "y2": 25}});
    ex(&mut s, "proto.interaction.add", json!({"id": go, "dest": b, "transition": {"type": "dissolve"}, "easing": easing}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    assert!(style(&html).contains("transition:transform 0.3s cubic-bezier(0,-10,1,10)"), "{}", style(&html));
}

#[test]
fn springs_play_sampled_over_their_settle_time_and_repeats_share_a_class() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    for y in [10, 50] {
        let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": y, "width": 20, "height": 20, "parent": a})));
        ex(
            &mut s,
            "proto.interaction.add",
            json!({"id": go, "dest": b, "transition": {"type": "moveIn", "direction": "bottom"}, "easing": "bouncy"}),
        );
    }
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    let css = style(&html);
    let home = screen(&html, 0);
    assert_eq!(home.matches("data-t=\"0\"").count(), 2, "the same transition is one class: {home}");
    let secs = (figcraft_doc::proto::Easing::Bouncy.seconds(300) * 1000.0).round() / 1000.0;
    assert!(css.contains(&format!("transition:transform {secs}s ease-out,")), "a fallback for browsers without linear(): {css}");
    assert!(css.contains(&format!("transition:transform {secs}s linear(0,")), "{css}");
    assert!(css.contains(".t0.from .in .m{transform:translate(0%,-100%)}"), "moving in downward starts above: {css}");
    assert!(!css.contains(".t0 .out .m"), "move in leaves the screen under it in place");
}

#[test]
fn pointer_links_play_their_transitions_and_hovering_shows_at_once() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 200})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 200})));
    let enter = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})));
    let hover = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 50, "width": 20, "height": 20, "parent": a})));
    let push = json!({"type": "push", "direction": "left"});
    ex(&mut s, "proto.interaction.add", json!({"id": enter, "trigger": {"type": "mouseEnter"}, "dest": b, "transition": push}));
    ex(&mut s, "proto.interaction.add", json!({"id": hover, "trigger": {"type": "onHover"}, "dest": b, "transition": push}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let home = screen(&html_of(&r), 0).to_string();
    assert!(home.contains("<a data-enter=\"#s1\" data-enter-t=\"0\" data-enter-r=\"1\""), "{home}");
    assert!(home.contains("<a data-hover=\"#s1\" aria-label"), "while hovering carries no transition: {home}");
    assert!(r["warnings"].to_string().contains("transitions while hovering"), "{}", r["warnings"]);

    // Smart animate on while hovering shows at once too: it is not said to play as a dissolve.
    ex(&mut s, "proto.interaction.remove", json!({"id": enter, "index": 0}));
    ex(&mut s, "proto.interaction.remove", json!({"id": hover, "index": 0}));
    ex(&mut s, "proto.interaction.add", json!({"id": hover, "trigger": {"type": "onHover"}, "dest": b, "transition": {"type": "smartAnimate"}}));
    let warnings = ex(&mut s, "file.exportPrototypeHtml", json!({}))["warnings"].to_string();
    assert!(warnings.contains("transitions while hovering") && !warnings.contains("smart animate"), "{warnings}");
}

#[test]
fn a_delayed_back_changes_screens_instantly_and_a_clicked_one_plays_the_reverse() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    let go = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a, "name": "Go"})));
    let back = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": b, "name": "Back"})));
    ex(&mut s, "proto.interaction.add", json!({"id": go, "dest": b, "transition": {"type": "push", "direction": "left"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": back, "action": {"type": "back"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": b, "trigger": {"type": "afterDelay", "ms": 1000}, "action": {"type": "back"}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    // In with a push and back by hand, then in again and back after the delay.
    let scenario = "tap('s0', 'Go'); advance(100); tap('s1', 'Back'); step(500, 'byHand'); tap('s0', 'Go'); advance(600); step(2000, 'delayed');";
    let Some(r) = play_with(&html, scenario, true) else { return };

    let home = screen(&html, 0);
    let class = |attr: &str| format!("t{}", home[home.find(&format!("data-{attr}=\"")).unwrap() + 8..].split('"').next().unwrap());
    assert_eq!(r["byHand"]["played"], json!([class("t"), class("r")]), "a Back by hand plays the push reversed");
    assert_eq!(r["delayed"]["hash"], "", "the delay went back: {r}");
    assert_eq!(r["delayed"]["played"], json!([class("t"), class("r"), class("t")]), "the delayed Back plays no transition");
}
