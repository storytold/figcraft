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
    ex(
        &mut s,
        "proto.interaction.add",
        json!({"id": off, "transition": {"type": "dissolve"}, "action": {"type": "openOverlay", "dest": tip, "position": "manual", "offset": [30, 40]}}),
    );
    ex(&mut s, "proto.interaction.add", json!({"id": none, "action": {"type": "openOverlay", "dest": gone}}));

    let r = ex(&mut s, "file.exportPrototypeHtml", json!({}));
    assert_eq!(r["frames"], 2, "the hidden frame is no screen");
    let html = html_of(&r);
    let screen = screen(&html, 0);
    assert!(screen.contains("style=\"left:45.000%;top:40.000%;width:20.000%;height:10.000%\""), "above the layer, centred on it: {screen}");
    assert!(screen.contains("style=\"left:15.000%;top:20.000%;width:20.000%;height:10.000%\""), "at the offset from the layer: {screen}");
    assert_eq!(screen.matches("href=\"#o").count(), 2, "no link to a hidden overlay");
    assert!(r["warnings"].to_string().contains("hidden or empty"));
    assert!(r["warnings"].to_string().contains("overlay transitions"), "an overlay's dissolve doesn't play: {}", r["warnings"]);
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
        format!("{push}:not(.from) .in img,{push}:not(.from) .out img{{transition:transform 0.45s {ease_in},opacity 0.45s {ease_in}}}"),
        format!("{push}.from .in img{{transform:translate(100%,0%)}}"),
        format!("{push} .out img{{transform:translate(-100%,0%)}}{push}.from .out img{{transform:none}}"),
        // Back plays the push the other way, as long and with the same easing.
        format!("{push_back}:not(.from) .in img,{push_back}:not(.from) .out img{{transition:transform 0.45s {ease_in}"),
        format!("{push_back}.from .in img{{transform:translate(-100%,0%)}}"),
        format!("{push_back} .out img{{transform:translate(100%,0%)}}"),
    ] {
        assert!(css.contains(&rule), "{rule}\n{css}");
    }

    // Slide out up: the current screen leaves upward on top, the next one rises 30% under it.
    let (slide, slide_back) = (class_of(screen(&html, 1), "t").unwrap(), class_of(screen(&html, 1), "r").unwrap());
    for rule in [
        format!("transition:transform 0.2s linear,opacity 0.2s linear}}{slide}.from .in img{{transform:translate(0%,30%)}}"),
        format!("{slide} .out img{{transform:translate(0%,-100%)}}"),
        format!("{slide} .out{{z-index:2}}"),
        // Reversed it is a slide in down: the screen shown comes down over the one left.
        format!("{slide_back}.from .in img{{transform:translate(0%,-100%)}}"),
        format!("{slide_back} .out img{{transform:translate(0%,30%)}}"),
    ] {
        assert!(css.contains(&rule), "{rule}\n{css}");
    }
    assert!(!css.contains(&format!("{slide_back} .out{{z-index")), "the slide in draws the screen shown on top");

    // Smart animate dissolves, the same both ways, and says so.
    let fade = class_of(screen(&html, 2), "t").unwrap();
    assert_eq!(class_of(screen(&html, 2), "r"), Some(fade.clone()), "a dissolve back is the same class");
    assert!(
        css.contains(&format!("{fade}:not(.from) .in img,{fade}:not(.from) .out img{{transition:transform 0.3s cubic-bezier(0.1,0.2,0.3,1.4)")),
        "{css}"
    );
    assert!(css.contains(&format!("{fade}.from .in img{{transform:translate(0%,0%);opacity:0}}")), "{css}");
    assert!(r["warnings"].to_string().contains("smart animate (plays as dissolve)"), "{}", r["warnings"]);

    // Instant links carry no transition; no transition is reported as left out.
    assert_eq!((class_of(screen(&html, 3), "t"), class_of(screen(&html, 3), "r")), (None, None));
    assert!(!r["warnings"].to_string().contains("transitions"), "{}", r["warnings"]);
    // The script plays the reached entry's transition forward and the left entry's reverse back.
    assert!(html.contains("history.replaceState({i:st.i+1,t:a.dataset.t,r:a.dataset.r},'')") && html.contains("n.i<st.i?st.r"));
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
    assert!(css.contains(".t0.from .in img{transform:translate(0%,-100%)}"), "moving in downward starts above: {css}");
    assert!(!css.contains(".t0 .out img"), "move in leaves the screen under it in place");
}
