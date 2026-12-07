//! Prototype as one HTML file (#2886): `file.exportPrototypeHtml` makes a page whose screens are
//! the frames and whose click interactions are links, and says what it left out.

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
    for js in ["pointerenter", "pointerleave", "dataset", "classList.add('hov')"] {
        assert!(html.contains(js), "the script follows the pointer: {js}");
    }
    let warnings = r["warnings"].to_string();
    for w in ["While hovering", "Mouse enter", "Mouse leave"] {
        assert!(!warnings.contains(w), "{w} is exported: {warnings}");
    }
    assert!(warnings.contains("http"), "{warnings}");
}

/// A browser just big enough for the exported script: screens are 100 by 100 at the origin, so a
/// hotspot's percentages are its pixels. `PAGE` holds the page's hotspots, `SCRIPT` its script.
const STUB: &str = r#"
const listeners = (o) => { o.l = {}; o.addEventListener = (t, f) => (o.l[t] = o.l[t] || []).push(f); o.fire = (t, e) => (o.l[t] || []).forEach((f) => f(e)); return o; };
const classes = () => { const s = new Set(); return { add: (c) => s.add(c), remove: (c) => s.delete(c), contains: (c) => s.has(c) }; };
const sections = {};
for (const m of PAGE.matchAll(/<section id="(s\d+)"/g)) sections[m[1]] = { id: m[1], classList: classes() };
const anchors = [...PAGE.matchAll(/<a([^>]*)>/g)].map((m) => {
  const attr = (n) => { const v = m[1].match(new RegExp(' ' + n + '="([^"]*)"')); return v && v[1].replace(/&amp;/g, '&'); };
  const pc = (n) => +m[1].match(new RegExp(n + ':([\\d.]+)%'))[1];
  const a = listeners({ href: attr('href'), dataset: {} });
  for (const d of m[1].matchAll(/ data-([a-z-]+)(?:="([^"]*)")?/g)) a.dataset[d[1].replace(/-(\w)/g, (_, c) => c.toUpperCase())] = d[2] === undefined ? '' : d[2].replace(/&amp;/g, '&');
  a.hash = a.href;
  a.closest = (sel) => (a.href && a.href.startsWith('#s') ? a : null);
  const [x, y, w, h] = [pc('left'), pc('top'), pc('width'), pc('height')];
  a.getBoundingClientRect = () => ({ left: x, top: y, right: x + w, bottom: y + h });
  a.name = attr('aria-label');
  return a;
});
const opened = [];
let entries = [{ hash: '', state: null }], at = 0;
const win = listeners({});
global.addEventListener = win.addEventListener;
global.location = {
  get hash() { return entries[at].hash; },
  set hash(v) { entries = entries.slice(0, at + 1); entries.push({ hash: v, state: null }); at++; win.fire('hashchange', {}); },
  set href(v) { opened.push(v); },
};
global.history = { get state() { return entries[at].state; }, replaceState: (s) => (entries[at].state = s), back: () => { if (at > 0) { at--; win.fire('hashchange', {}); } } };
global.window = { open: (u) => opened.push('tab:' + u) };
global.document = listeners({ body: { classList: classes() }, documentElement: listeners({}), querySelectorAll: () => anchors, querySelector: (s) => sections[s.slice(1)] });
eval(SCRIPT);
const hot = (n) => anchors.find((a) => a.name === n);
const mouse = { pointerType: 'mouse' }, touch = { pointerType: 'touch' };
const enter = (n, e = mouse) => hot(n).fire('pointerenter', e);
const leave = (n, e = mouse) => hot(n).fire('pointerleave', e);
const move = (x, y, e = mouse) => document.fire('pointermove', { ...e, clientX: x, clientY: y });
const click = (n) => document.fire('click', { target: hot(n), preventDefault() {} });
const shown = () => (document.body.classList.contains('h') ? Object.values(sections).find((s) => s.classList.contains('hov')).id + ' (hover)' : location.hash || 'start');
const check = (what, got, want) => { if (got !== want) { console.error(what + ': got ' + got + ', want ' + want); process.exit(1); } };
const restart = (hash) => { entries = [{ hash, state: null }]; at = 0; };

enter('hover');
check('hovering shows its screen', shown(), 's1 (hover)');
leave('hover');
move(10, 10);
check('the hidden hotspot is not left while the pointer stays in its place', shown(), 's1 (hover)');
check('hovering makes no history entry', entries.length, 1);
move(50, 50);
check('leaving its place returns, then its mouse leave fires', shown(), '#s2');
check('mouse leave marks its entry', history.state, 1);

restart('');
enter('hover');
document.documentElement.fire('pointerleave', mouse);
check('leaving the window also leaves the hotspot', shown(), '#s2');

restart('');
enter('enter');
check('mouse enter navigates', shown(), '#s1');
enter('back');
check('mouse enter goes back to a screen the prototype showed', shown(), 'start');

restart('#s1');
enter('back');
leave('leave');
check('back never leaves the prototype at the start of its history', shown(), '#s1');
check('nothing opened', opened.length, 0);
leave('leave', touch);

restart('');
enter('tap', touch);
check('a tap does not hover', shown(), 'start');
click('tap');
leave('tap', touch);
move(90, 90, touch);
check('a tap clicks', shown(), '#s1');
enter('web');
check('a web link on mouse enter', opened.join(), 'https://example.com/?a=1&b=2');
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
    let (hover, enter, tap) = (layer(&mut s, a, 0, 0, "hover"), layer(&mut s, a, 40, 0, "enter"), layer(&mut s, a, 0, 40, "tap"));
    let web = layer(&mut s, a, 70, 70, "web");
    let (leave, back) = (layer(&mut s, b, 0, 0, "leave"), layer(&mut s, b, 40, 40, "back"));
    let add = |s: &mut Session, id: NodeId, trigger: &str, action: Value| {
        ex(s, "proto.interaction.add", json!({"id": id, "trigger": {"type": trigger}, "action": action}));
    };
    add(&mut s, hover, "onHover", json!({"type": "navigate", "dest": b}));
    add(&mut s, hover, "mouseLeave", json!({"type": "navigate", "dest": c}));
    add(&mut s, enter, "mouseEnter", json!({"type": "navigate", "dest": b}));
    add(&mut s, tap, "onHover", json!({"type": "navigate", "dest": c}));
    add(&mut s, tap, "onClick", json!({"type": "navigate", "dest": b}));
    add(&mut s, web, "mouseEnter", json!({"type": "openUrl", "url": "https://example.com/?a=1&b=2", "newTab": false}));
    add(&mut s, leave, "mouseLeave", json!({"type": "back"}));
    add(&mut s, back, "mouseEnter", json!({"type": "back"}));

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
