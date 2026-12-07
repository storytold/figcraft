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
