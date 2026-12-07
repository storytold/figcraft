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

/// The layer of overlay `n`, up to its own links' end.
fn layer(html: &str, n: usize) -> &str {
    let at = html.find(&format!("<div id=\"o{n}\"")).unwrap();
    &html[at..at + html[at..].find("</div></div>").unwrap()]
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
fn overlays_open_on_click_as_hidden_layers_of_the_screen_and_close() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 400, "name": "Home"})));
    let menu = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100, "name": "Menu"})));
    let sheet = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 200, "height": 100, "name": "Sheet"})));
    let open = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 20, "width": 40, "height": 10, "parent": home})));
    let below = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 100, "width": 40, "height": 10, "parent": home})));
    let close = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": menu, "name": "Close"})));
    let more = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 50, "width": 10, "height": 10, "parent": menu})));
    let again = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": sheet})));
    let swap = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 0, "width": 10, "height": 10, "parent": sheet})));
    ex(&mut s, "proto.interaction.add", json!({"id": open, "action": {"type": "openOverlay", "dest": menu, "background": "#00000080"}}));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": below, "action": {"type": "openOverlay", "dest": menu, "position": "manual", "closeOnOutside": false}}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": close, "action": {"type": "closeOverlay"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": more, "action": {"type": "openOverlay", "dest": sheet, "position": "bottomCenter"}}));
    ex(&mut s, "proto.interaction.add", json!({"id": again, "action": {"type": "openOverlay", "dest": sheet}}));
    ex(&mut s, "proto.interaction.add", json!({"id": swap, "action": {"type": "swapOverlay", "dest": menu}}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    let screen = screen(&html, 0);
    // The centred menu with a dimmed background that a click outside closes.
    assert!(screen.contains("href=\"#o0\""), "the click opens the overlay: {screen}");
    let o0 = layer(screen, 0);
    assert!(o0.starts_with("<div id=\"o0\" class=\"o\" hidden data-out style=\"background:#00000080\">"), "{o0}");
    assert!(o0.contains("aria-label=\"Menu\" style=\"left:25.000%;top:37.500%;width:50.000%;height:25.000%\""), "centred: {o0}");
    assert!(o0.contains("href=\"#x\" aria-label=\"Close\""), "the overlay's own link closes it");
    // A modal dialog whose image sits next to its links, so assistive technology finds the links.
    assert!(o0.contains("<div class=\"d\" role=\"dialog\" aria-modal=\"true\" tabindex=\"-1\" aria-label=\"Menu\""), "{o0}");
    assert!(o0.contains("<span class=\"i i0\" role=\"img\" aria-label=\"Menu\"></span><a "), "{o0}");
    // From inside the menu, the sheet at the screen's bottom, over the menu.
    assert!(o0.contains("href=\"#o1\""), "{o0}");
    let o1 = layer(screen, 1);
    assert!(o1.contains("style=\"left:0.000%;top:75.000%;width:100.000%;height:25.000%\""), "bottom centre: {o1}");
    assert!(!o1.contains("href=\"#o"), "an overlay doesn't open itself again inside itself");
    // Manual without an offset: right below the layer that opened it; no background, stays open on outside clicks.
    assert!(screen.contains("<div id=\"o2\" class=\"o\" hidden>"), "{screen}");
    assert!(screen.contains("style=\"left:5.000%;top:27.500%;width:50.000%;height:25.000%\""), "below its layer: {screen}");
    assert!(screen.find("id=\"o1\"").unwrap() > screen.find("id=\"o0\"").unwrap(), "a nested overlay comes after the one it shows over");
    // Each overlay frame's image is in the file once, shared by its layers.
    assert_eq!(html.matches(".i0{background-image:url(data:image/png;base64,").count(), 1);
    assert!(html.contains(".i1{background-image:") && !html.contains(".i2{"), "two overlay frames, two images");
    assert_eq!(screen.matches("class=\"i i0\"").count(), 2, "the menu shows from two places");
    assert!(html.contains("'#o'") && html.contains("'#x'") && html.contains("dataset.out"), "the script opens and closes overlays");
    assert!(html.contains(".inert=") && html.contains("firstChild.focus()"), "only the top overlay can be used, and it gets the focus");
    let warnings = r["warnings"].to_string();
    assert!(!warnings.contains("\"left out: overlays\""), "{warnings}");
    assert!(warnings.contains("swap overlay") && warnings.contains("from inside themselves"), "{warnings}");
}

#[test]
fn overlays_anchored_to_their_layer_and_of_hidden_frames() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let tip = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 40, "height": 20})));
    let gone = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 40, "height": 20})));
    ex(&mut s, "node.set", json!({"ids": [gone], "visible": false}));
    let btn = idv(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 100, "width": 20, "height": 20, "parent": home})));
    let off = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": home})));
    let none = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 0, "width": 20, "height": 20, "parent": home})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": btn, "action": {"type": "openOverlay", "dest": tip, "position": "topCenter", "anchor": "triggerOutside"}}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": off, "action": {"type": "openOverlay", "dest": tip, "position": "manual", "offset": [30, 40]}}));
    ex(&mut s, "proto.interaction.add", json!({"id": none, "action": {"type": "openOverlay", "dest": gone}}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 2, "the hidden frame is no screen");
    let html = html_of(&r);
    let screen = screen(&html, 0);
    assert!(screen.contains("style=\"left:45.000%;top:40.000%;width:20.000%;height:10.000%\""), "above the layer, centred on it: {screen}");
    assert!(screen.contains("style=\"left:15.000%;top:20.000%;width:20.000%;height:10.000%\""), "at the offset from the layer: {screen}");
    assert_eq!(screen.matches("href=\"#o").count(), 2, "no link to a hidden overlay");
    assert!(r["warnings"].to_string().contains("hidden or empty"));
}

#[test]
fn overlays_and_their_links_stop_at_the_screen_edge() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let menu = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100})));
    let open = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": home})));
    let inside = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": menu})));
    let edge = idv(&ex(&mut s, "shape.rectangle", json!({"x": 40, "y": 40, "width": 20, "height": 20, "parent": menu})));
    let past = idv(&ex(&mut s, "shape.rectangle", json!({"x": 60, "y": 60, "width": 20, "height": 20, "parent": menu})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": open, "action": {"type": "openOverlay", "dest": menu, "position": "manual", "offset": [150, 150]}}),
    );
    for id in [inside, edge, past] {
        ex(&mut s, "proto.interaction.add", json!({"id": id, "action": {"type": "closeOverlay"}}));
    }

    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));
    assert!(html.contains(".o{position:absolute;inset:0;overflow:hidden}"), "the overlay is cut at the screen's edge");
    let o0 = layer(screen(&html, 0), 0);
    assert!(o0.contains("style=\"left:75.000%;top:75.000%;width:50.000%;height:50.000%\""), "half past the edge: {o0}");
    assert_eq!(o0.matches("href=\"#x\"").count(), 2, "a link wholly past the edge is left out: {o0}");
    assert!(o0.contains("style=\"left:0.000%;top:0.000%;width:20.000%;height:20.000%\""), "a link on the screen stays whole: {o0}");
    assert!(o0.contains("style=\"left:40.000%;top:40.000%;width:10.000%;height:10.000%\""), "a link across the edge stops there: {o0}");
}

#[test]
fn overlays_wholly_off_their_screen_are_left_out() {
    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let menu = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100})));
    let away = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": home})));
    let close = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": menu})));
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": away, "action": {"type": "openOverlay", "dest": menu, "position": "manual", "offset": [500, 0], "closeOnOutside": false}}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": close, "action": {"type": "closeOverlay"}}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    let html = html_of(&r);
    assert!(!html.contains("id=\"o0\"") && !html.contains("href=\"#o"), "nothing opens an overlay no one could see or close");
    assert!(!html.contains(".i0{"), "and its image is not in the file");
    assert!(r["warnings"].to_string().contains("wholly off their screen"), "{}", r["warnings"]);
}

/// The exported script, played by `tests/proto_html_overlay.js` in Node: clicks and focus open and
/// close overlays, and nothing under the top one can be clicked or tabbed to. Skipped without Node.
#[test]
fn overlay_script_opens_closes_and_keeps_the_rest_out_of_reach() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let mut s = Session::new();
    let home = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 400})));
    let menu = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100})));
    let open = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 20, "width": 40, "height": 10, "parent": home})));
    ex(&mut s, "proto.interaction.add", json!({"id": open, "action": {"type": "openOverlay", "dest": menu}}));
    let html = html_of(&ex(&mut s, "file.exportPrototypeHtml", json!({})));

    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("proto_html_overlay.js");
    let Ok(mut node) = Command::new("node").arg(&harness).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else {
        eprintln!("skipped: no `node` to play the exported script");
        return;
    };
    node.stdin.take().unwrap().write_all(html.as_bytes()).unwrap();
    let out = node.wait_with_output().unwrap();
    let report = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{report}");
    assert!(report.contains("ok   a click opens the overlay"), "{report}");
}
