//! Prototype commands: interactions, flows, settings, presenting.

use std::collections::BTreeSet;

use figcraft_doc::proto::{
    Action, DeviceRotation, Easing, Expr, Flow, Interaction, MAX_DELAY_MS, MAX_DURATION_MS, MAX_EXPR_DEPTH, OverlayPosition, PrototypeSettings,
    Transition, Trigger, noun, walk_mut,
};
use figcraft_doc::{Document, NodeId, NodeKind, VariableValue, Variables};
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{boolean, color, f64_of, get, id, num, opt_id, parse, req_id, req_num, req_targets, string};
use crate::{Result, Session, bad, spec};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "proto.interaction.add",
            "Add interaction",
            "{id?, trigger? {type: onClick|onHover|onPress|onDrag|mouseEnter|mouseLeave|mouseDown|mouseUp|afterDelay {ms}|keyPress {key (a key or a combination: Shift+K, Ctrl+Alt+Delete; or a controller button: Gamepad A|B|X|Y|LB|RB|LT|RT|View|Menu|LS|RS|Up|Down|Left|Right|Home)}|keyRelease {key (as keyPress; fires as it comes back up)}|afterVideoEnds|videoTime {secs} (both on a layer with a video fill; each time round when it loops)}, action {type: navigate {preserveScroll?}|back|scrollTo {offset? [x, y] (where the layer ends up from the top-left)}|openOverlay {position?, anchor? screen|triggerInside|triggerOutside (default screen; the trigger ones measure the position preset on the layer that opens the overlay: outside puts top presets above it and bottom presets below it, edges lined up), offset? [x, y] (position manual: the overlay's top-left from the top-left of the layer that opens it; without it, right below that layer), close_on_outside? (default true), background?}|swapOverlay|closeOverlay|openUrl {url, openInNewTab? (default true; false opens it in place of the prototype where the viewer's tab can go there: the web build)}|changeTo|setVariable {variable, value | expression (text, e.g. \"count + 1\")}|setVariableMode {collection, mode}|conditional {blocks [{condition? | expression? (text, e.g. \"count >= 3\"), actions}]}|video {dest (a layer with a video fill), op playPause|play|pause|muteUnmute|mute|unmute|skipForward|skipBackward|skipTo, secs? (how far a skip goes, or where skipTo goes; 0–86400)} (mute is state only: FigCraft plays videos without sound), dest?}, actions? [..], dest? (without action: a click-navigate to it), transition? {type: instant|dissolve|smartAnimate|moveIn|moveOut|push|slideIn|slideOut, direction?: left|right|top|bottom}, durationMs? | duration_ms?, easing? linear|easeIn|easeOut|easeInOut|easeInBack|easeOutBack|easeInOutBack|gentle|quick|bouncy|slow|{customBezier {x1, y1, x2, y2}}|{customSpring {mass, stiffness, damping}}, delayMs? | delay_ms? (mouse enter, leave, down and up: how long after the gesture the actions run; keyPress: how long the key must be held before it fires, a release sooner cancels it; keyRelease: fires only when the key was held at least this long; up to 600000)} — or {id, dest} for a click-navigate. The first wire between two screens not yet in a prototype (no flow starts at them, no wire leads from or to them) starts a flow at the screen it leads from. Returns {index, flow? {name, start} (the flow it started)}",
            true,
            add
        ),
        spec!("proto.interaction.clear", "Remove all interactions", "{ids?}", true, |s, p| {
            let ids = req_targets("proto.interaction.clear", s, p)?;
            let doc = s.doc_mut()?;
            for i in ids {
                doc.get_mut(i)?.interactions.clear();
            }
            ok()
        }),
        spec!("proto.interaction.remove", "Remove interaction", "{id?, index}", true, |s, p| {
            let cmd = "proto.interaction.remove";
            let k = index(cmd, p)?;
            let mut hit = false;
            for i in req_targets(cmd, s, p)? {
                let n = s.doc_mut()?.get_mut(i)?;
                if k < n.interactions.len() {
                    n.interactions.remove(k);
                    hit = true;
                }
            }
            if !hit {
                return Err(bad(cmd, format!("no interaction {k}")));
            }
            ok()
        }),
        spec!(
            "proto.interaction.set",
            "Edit interaction",
            "{id?, index, interaction? {..} (replaces it whole), trigger?, action? (first action), actions?, transition?, durationMs? | duration_ms?, easing?, delayMs? | delay_ms?}  patch fields on top of the current interaction (or of interaction); a duration, easing or delay given here replaces the variable bound to it",
            true,
            set
        ),
        spec!(
            "proto.interaction.bind",
            "Bind variable to interaction timing",
            "{id?, index, field duration|delay|easing, variable (name or id; null unbinds)}  duration and delay take a number variable (milliseconds), easing an easing variable; the interaction takes the variable's value in its layer's modes, so a mode change (in the file or by a prototype action) re-times it",
            true,
            bind
        ),
        spec!("proto.flow.add", "Add flow starting point", "{start? (top-level frame id; default selection), name?}", true, |s, p| {
            let cmd = "proto.flow.add";
            let start = id(p, "start").or_else(|| s.selection().first().copied()).ok_or_else(|| bad(cmd, "select a top-level frame"))?;
            let page = s.page()?;
            let doc = s.doc_mut()?;
            if doc.top_level_frame(start) != Some(start) {
                return Err(bad(cmd, "a flow starts at a top-level frame"));
            }
            let name = start_flow(doc, page, start, string(p, "name"))?;
            Ok(json!({"name": name, "start": start}))
        }),
        spec!("proto.flow.rename", "Rename flow", "{start, name?, description?, formatted?: the description is Markdown}", true, |s, p| {
            let cmd = "proto.flow.rename";
            let start = req_id(cmd, p, "start")?;
            let name = string(p, "name").map(|n| n.trim().to_string());
            if name.as_deref() == Some("") {
                return Err(bad(cmd, "`name` can't be empty"));
            }
            let desc = string(p, "description");
            let page = s.page()?;
            let NodeKind::Page { flows, .. } = &mut s.doc_mut()?.get_mut(page)?.kind else { return Err(bad(cmd, "not a page")) };
            let f = flows.iter_mut().find(|f| f.start == start).ok_or_else(|| bad(cmd, "no flow starts at that frame"))?;
            if let Some(n) = name {
                f.name = n;
            }
            if let Some(d) = desc {
                f.description = d;
            }
            if let Some(on) = boolean(p, "formatted") {
                f.formatted = on;
            }
            ok()
        }),
        spec!(
            "proto.flow.move",
            "Move flow starting point",
            "{start (the frame the flow starts at), to (another top-level frame of the page, where no flow starts)}  the flow keeps its name, description and place in the list",
            true,
            |s, p| {
                let cmd = "proto.flow.move";
                let (start, to) = (req_id(cmd, p, "start")?, req_id(cmd, p, "to")?);
                let page = s.page()?;
                let doc = s.doc_mut()?;
                if doc.top_level_frame(to) != Some(to) || doc.page_of(to) != Some(page) {
                    return Err(bad(cmd, "a flow starts at a top-level frame of the page"));
                }
                let NodeKind::Page { flows, .. } = &mut doc.get_mut(page)?.kind else { return Err(bad(cmd, "not a page")) };
                if start != to && flows.iter().any(|f| f.start == to) {
                    return Err(bad(cmd, "a flow already starts at that frame"));
                }
                let f = flows.iter_mut().find(|f| f.start == start).ok_or_else(|| bad(cmd, "no flow starts at that frame"))?;
                f.start = to;
                Ok(json!({"name": f.name, "start": to}))
            }
        ),
        spec!("proto.flow.remove", "Remove flow", "{start}", true, |s, p| {
            let start = req_id("proto.flow.remove", p, "start")?;
            let page = s.page()?;
            if let NodeKind::Page { flows, .. } = &mut s.doc_mut()?.get_mut(page)?.kind {
                flows.retain(|f| f.start != start);
            }
            ok()
        }),
        spec!(
            "proto.settings",
            "Prototype settings",
            "{page? (page id; default: the page on screen), device? (a device name, \"Custom size\" or \"None\"; any case; another name is refused with the list), background?, rotation? portrait|landscape (or 0|90; phones and tablets turn), color? (one of the device's colours by name), width?, height? (the custom size's screen, 1–10000 points; picks \"Custom size\"), responsive? bool (frames resize to the screen and their constraints and auto layout respond)} → the page's settings after the call (none given: reads them)",
            true,
            settings
        ),
        spec!(
            "proto.present",
            "Present",
            "{start? (frame id; default: the selected frame, else the first flow, else the first frame), link? (a prototype link, `figcraft://present/<frame id>` as proto.link gives it: starts at its frame), window? (true: in an OS window of its own beside the editor, which stays usable and the prototype follows its edits; closing the window ends it; where the app can't open another window it presents in a tab, and says so; default false)}",
            false,
            |s, p| {
                let start = start_frame(s, p, "proto.present")?;
                s.request_ui("present", json!({"start": start, "window": boolean(p, "window").unwrap_or(false)}));
                Ok(json!({"start": start}))
            }
        ),
        spec!(
            "proto.link",
            "Copy prototype link",
            "{start? (frame id; default as proto.present)}  → {link, start}: a link to the prototype from that frame (`figcraft://present/<frame id>`); proto.present {link} or pasting it in the file presents from there",
            false,
            |s, p| {
                let start = start_frame(s, p, "proto.link")?;
                Ok(json!({"link": present_link(start), "start": start}))
            }
        ),
        spec!(
            "proto.preview",
            "Open prototype preview",
            "{start? (frame id; default as proto.present), window? (true: in an OS window of its own, for another screen, where the app can open one; default false), follow? (true: the editor selects and shows each screen the prototype reaches; default false)}  a floating preview pane over the canvas that follows edits live",
            false,
            |s, p| {
                let start = start_frame(s, p, "proto.preview")?;
                let (window, follow) = (boolean(p, "window").unwrap_or(false), boolean(p, "follow").unwrap_or(false));
                s.request_ui("preview", json!({"start": start, "window": window, "follow": follow}));
                Ok(json!({"start": start}))
            }
        ),
        spec!("proto.closePreview", "Close prototype preview", "{}", false, |s, _| {
            s.request_ui("preview.close", json!({}));
            ok()
        }),
        spec!(
            "proto.presentOptions",
            "Presentation options",
            "{scale? fit|fitWidth|fill|actual, deviceFrame? bool, hotspotHints? bool, laserPointer? bool, inspect? bool, hideUi? bool}  how the presenter sizes the prototype (Fit scales down to fit, Fit width fills the width, Fill covers the window, Actual shows it at 100%), whether it draws the device, whether a click where nothing reacts flashes the hotspots (on by default), whether to highlight the local pointer (off by default), whether the Inspect panel shows the properties of the layer under the pointer, and whether the bars are hidden (Hide UI: the prototype alone; Cmd/Ctrl+\\ shows them again); kept for later presentations",
            false,
            |s, p| {
                let cmd = "proto.presentOptions";
                let mut data = serde_json::Map::new();
                if let Some(v) = p.get("scale").filter(|v| !v.is_null()) {
                    let scale = v.as_str().filter(|x| PRESENT_SCALES.contains(x)).ok_or_else(|| bad(cmd, "scale: fit|fitWidth|fill|actual"))?;
                    data.insert("scale".into(), json!(scale));
                }
                for key in ["deviceFrame", "hotspotHints", "laserPointer", "inspect", "hideUi"] {
                    if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
                        data.insert(key.into(), json!(v.as_bool().ok_or_else(|| bad(cmd, format!("{key}: true|false")))?));
                    }
                }
                if data.is_empty() {
                    return Err(bad(cmd, "nothing to set: scale, deviceFrame, hotspotHints, laserPointer, inspect or hideUi"));
                }
                s.request_ui("present.options", Value::Object(data));
                ok()
            }
        ),
        spec!(
            "proto.linkNotice",
            "Notice before leaving for a link",
            "{show? (default true; false skips it)}  whether a presented prototype's Open link the viewer clicked (or fired by a key) first says that it leaves the prototype, with Open link and Cancel (a link a delay or hover fired always does); kept with the preferences → {shown}",
            false,
            |s, p| {
                let show = boolean(p, "show").unwrap_or(true);
                s.prefs.link_notice_skipped = !show;
                s.prefs_unsaved = true;
                Ok(json!({"shown": show}))
            }
        ),
    ]
}

/// The device setting `name` stands for, as the device picker names it: "None", "Custom size" or a
/// model of [`PrototypeSettings::DEVICES`], whatever its case and the spaces around it.
fn known_device(name: &str) -> Option<&'static str> {
    let name = name.trim();
    ["None", PrototypeSettings::CUSTOM_DEVICE]
        .into_iter()
        .chain(PrototypeSettings::DEVICES.iter().map(|d| d.name))
        .find(|d| d.eq_ignore_ascii_case(name))
}

/// What `proto.settings` answers: the page's prototype settings (the device as the picker names it,
/// the colour shown, the screen as presented, `null` without a device).
fn settings_json(ps: &PrototypeSettings) -> Value {
    let screen = ps.device().map(|d| json!({"width": d.width, "height": d.height}));
    json!({
        "ok": true,
        "device": ps.device,
        "background": format!("#{}", ps.background.to_hex()),
        "rotation": ps.rotation,
        "color": ps.device_color().map(|c| c.name),
        "screen": screen,
        "customSize": {"width": ps.custom_size[0], "height": ps.custom_size[1]},
        "responsive": ps.responsive,
    })
}

/// `proto.settings`: everything is checked before anything changes; an unknown device is refused
/// with the devices to pick from, as an unknown colour is. Answers the settings as they are after
/// the call, so a call without parameters reads them.
fn settings(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.settings";
    // Another page of the file than the one on screen (a presentation in a window of its own plays
    // one) changes without the editor's page or selection moving.
    let page = match opt_id(cmd, p, "page")? {
        Some(page) => page,
        None => s.page()?,
    };
    let bg = color(p, "background");
    let dev = match p.get("device") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let name = v.as_str().unwrap_or_default();
            let found = known_device(name).ok_or_else(|| {
                let names: Vec<&str> =
                    ["None", PrototypeSettings::CUSTOM_DEVICE].into_iter().chain(PrototypeSettings::DEVICES.iter().map(|d| d.name)).collect();
                bad(cmd, format!("unknown device {}: device is one of {}", figcraft_format::clip(&v.to_string(), 60), names.join("|")))
            })?;
            Some(found.to_string())
        }
    };
    let rot = match p.get("rotation") {
        None | Some(Value::Null) => None,
        Some(v) => Some(rotation_of(v).ok_or_else(|| bad(cmd, "rotation: portrait|landscape"))?),
    };
    let side = |key: &str| -> Result<Option<f64>> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().and_then(PrototypeSettings::custom_side).map(Some).ok_or_else(|| bad(cmd, format!("{key}: 1–10000 points"))),
        }
    };
    let (w, h) = (side("width")?, side("height")?);
    let responsive = match p.get("responsive") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_bool().ok_or_else(|| bad(cmd, "responsive: true|false"))?),
    };
    let col = match p.get("color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str().ok_or_else(|| bad(cmd, "color: one of the device's colour names"))?.trim().to_string()),
    };
    let NodeKind::Page { prototype, .. } = &s.doc()?.get(page)?.kind else { return Err(bad(cmd, "not a page")) };
    let mut next = prototype.clone();
    if let Some(c) = bg {
        next.background = c;
    }
    if let Some(d) = dev {
        next.device = d;
    }
    if let Some(r) = rot {
        next.rotation = r;
    }
    // A width or height is the custom size's: it picks "Custom size".
    if w.is_some() || h.is_some() {
        next.custom_size = [w.unwrap_or(next.custom_size[0]), h.unwrap_or(next.custom_size[1])];
        next.device = PrototypeSettings::CUSTOM_DEVICE.into();
    }
    if let Some(r) = responsive {
        next.responsive = r;
    }
    let colors = next.model().map_or(&[][..], |m| m.colors);
    match col {
        Some(c) if c.is_empty() => next.color.clear(),
        Some(c) => {
            let found = colors.iter().find(|x| x.name.eq_ignore_ascii_case(&c)).ok_or_else(|| {
                let names: Vec<&str> = colors.iter().map(|x| x.name).collect();
                bad(cmd, if names.is_empty() { "this device has no colours".to_string() } else { format!("color: {}", names.join("|")) })
            })?;
            next.color = found.name.into();
        }
        // Another device keeps the colour only if it comes in it.
        None if !colors.iter().any(|x| x.name == next.color) => next.color.clear(),
        None => {}
    }
    let answer = settings_json(&next);
    if next != *prototype
        && let NodeKind::Page { prototype, .. } = &mut s.doc_mut()?.get_mut(page)?.kind
    {
        *prototype = next;
    }
    Ok(answer)
}

/// Resize top-level `frame` to a screen of `(w, h)` as a responsive prototype does: its children
/// follow their constraints and auto layout flows again (fill layers stretch, text wraps), exactly
/// as when the frame is resized in the editor; an axis the frame hugs keeps hugging its content.
/// Used by the player on its own copy of the document.
pub fn respond(doc: &mut Document, frame: NodeId, (w, h): (f64, f64)) {
    if !(w.is_finite() && h.is_finite()) || doc.node(frame).is_none_or(|n| !n.kind.is_frame_like()) {
        return;
    }
    let (w, h) = (w.clamp(1.0, 100_000.0), h.clamp(1.0, 100_000.0));
    if doc.node(frame).is_some_and(|n| (n.width - w).abs() < 1e-9 && (n.height - h).abs() < 1e-9) {
        return;
    }
    doc.take_dirty();
    let before = doc.clone();
    if super::props::resize_node(doc, frame, w, h).is_ok() {
        crate::normalize(doc, &before);
    }
}

/// The presenter's scale options (`proto.presentOptions {scale}`).
pub const PRESENT_SCALES: [&str; 4] = ["fit", "fitWidth", "fill", "actual"];

/// A device rotation from a command value: `portrait` / `landscape`, or 0 / 90 degrees.
fn rotation_of(v: &Value) -> Option<DeviceRotation> {
    match v {
        Value::String(s) => DeviceRotation::parse(s),
        Value::Number(n) => n.as_f64().and_then(|a| DeviceRotation::parse(&format!("{a}"))),
        _ => None,
    }
}

/// Links to a prototype from one of its frames: `figcraft://present/<frame id>`.
pub const PRESENT_LINK: &str = "figcraft://present/";

/// The link to the prototype from `frame` (Cmd/Ctrl+L in the presenter, `proto.link`).
pub fn present_link(frame: NodeId) -> String {
    format!("{PRESENT_LINK}{}", frame.0)
}

/// The frame a prototype link starts at (`None` for anything else).
pub fn parse_present_link(s: &str) -> Option<NodeId> {
    let digits = s.trim().strip_prefix(PRESENT_LINK)?.trim_end_matches('/');
    // Digits only: `u64::parse` would also accept a leading '+'.
    digits.bytes().all(|b| b.is_ascii_digit()).then_some(digits)?.parse().ok().map(NodeId)
}

/// Ask the UI to present (full screen or in the preview pane) from [`start_frame`].
/// The frame a presentation starts at: `link`'s or `start`'s top-level frame, else the selected
/// frame, else the page's first flow, else its first frame.
fn start_frame(s: &Session, p: &Value, cmd: &str) -> Result<NodeId> {
    let ds = s.ds()?;
    let link = match string(p, "link") {
        Some(l) => Some(parse_present_link(&l).ok_or_else(|| bad(cmd, "link: a prototype link, figcraft://present/<frame id>"))?),
        None => None,
    };
    Ok(match link.or_else(|| id(p, "start")) {
        // A layer inside a frame presents its top-level frame.
        Some(f) => ds.doc.top_level_frame(f).ok_or_else(|| bad(cmd, "`start` isn't a frame or inside one"))?,
        None => ds
            .selection
            .first()
            .and_then(|i| ds.doc.top_level_frame(*i))
            .or_else(|| match &ds.doc.node(ds.page)?.kind {
                NodeKind::Page { flows, .. } => flows.first().map(|f| f.start),
                _ => None,
            })
            .or_else(|| ds.doc.top_frames(ds.page).first().copied())
            .ok_or_else(|| bad(cmd, "no frame to present"))?,
    })
}

/// Start a flow at top-level frame `start` of `page`, named `name` (blank or none: the first unused
/// "Flow N"); a flow already starting there stays as it is. Returns the flow's name. A new flow's
/// description is formatted (it has nothing written before formatting to keep as it is).
pub(super) fn start_flow(doc: &mut Document, page: NodeId, start: NodeId, name: Option<String>) -> Result<String> {
    let NodeKind::Page { flows, .. } = &mut doc.get_mut(page)?.kind else { return Ok(String::new()) };
    if let Some(f) = flows.iter().find(|f| f.start == start) {
        return Ok(f.name.clone());
    }
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
        let mut k = flows.len() + 1;
        while flows.iter().any(|f| f.name == format!("Flow {k}")) {
            k += 1;
        }
        format!("Flow {k}")
    });
    flows.push(Flow { name: name.clone(), start, description: String::new(), formatted: true });
    Ok(name)
}

/// The top-level frames `actions` lead to: where they navigate or open or swap an overlay; a
/// section leads to the frame the player opens in it.
fn screen_dests<'a>(doc: &'a Document, actions: &'a [Action]) -> impl Iterator<Item = NodeId> + 'a {
    figcraft_doc::proto::walk(actions)
        .filter_map(|a| match a {
            Action::Navigate { dest, .. } | Action::OpenOverlay { dest, .. } | Action::SwapOverlay { dest } => Some(*dest),
            _ => None,
        })
        .filter_map(|d| crate::proto_run::navigate_target(doc, d, &Default::default()))
        .filter(|f| doc.top_level_frame(*f) == Some(*f))
}

/// The top-level frames of `page` already in a prototype: a flow starts at them, or a wire leads
/// from a layer in one to another screen, or into one.
fn connected_frames(doc: &Document, page: NodeId) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    let Some(pn) = doc.node(page) else { return out };
    if let NodeKind::Page { flows, .. } = &pn.kind {
        out.extend(flows.iter().map(|f| f.start));
    }
    for i in doc.subtree(page) {
        let Some(n) = doc.node(i) else { continue };
        if n.interactions.is_empty() {
            continue;
        }
        let Some(src) = doc.top_level_frame(i) else { continue };
        for dst in n.interactions.iter().flat_map(|it| screen_dests(doc, &it.actions)).filter(|d| *d != src) {
            out.extend([src, dst]);
        }
    }
    out
}

/// When `actions` given to layer `from` make the first wire between two screens that weren't in a
/// prototype yet, a flow starts at the screen it leads from: the page and that frame. Asked before
/// the document changes, so an edit that re-points an existing wire starts nothing.
pub(super) fn new_flow_start(doc: &Document, from: NodeId, actions: &[Action]) -> Option<(NodeId, NodeId)> {
    let src = doc.top_level_frame(from)?;
    let to: Vec<NodeId> = screen_dests(doc, actions).filter(|d| *d != src).collect();
    if to.is_empty() {
        return None;
    }
    let page = doc.page_of(src)?;
    let linked = connected_frames(doc, page);
    (!linked.contains(&src) && to.iter().all(|d| !linked.contains(d) && doc.page_of(*d) == Some(page))).then_some((page, src))
}

/// Start the flow [`new_flow_start`] found, in the command that made the wire so one undo takes
/// both. Returns `{name, start}` of the flow it started.
pub(super) fn start_first_flow(doc: &mut Document, start: Option<(NodeId, NodeId)>) -> Result<Option<Value>> {
    let Some((page, start)) = start else { return Ok(None) };
    Ok(Some(json!({"name": start_flow(doc, page, start, None)?, "start": start})))
}

/// Every node an action points at must exist.
fn check_dests(cmd: &str, s: &Session, it: &Interaction) -> Result<()> {
    check_action_dests(cmd, s.doc()?, &it.actions)
}

/// Every node `actions` (and what they nest) point at must exist in `doc`.
pub(crate) fn check_action_dests(cmd: &str, doc: &Document, actions: &[Action]) -> Result<()> {
    for a in figcraft_doc::proto::walk(actions) {
        if let Some(d) = a.dest()
            && !doc.contains(d)
        {
            return Err(bad(cmd, format!("destination {d} doesn't exist")));
        }
        super::proto_video::check_action(cmd, doc, a)?;
    }
    Ok(())
}

/// Variables, collections and modes an expression names by name, stored by id.
pub(crate) fn canonical_expr(vars: &Variables, e: &mut Expr, depth: usize) {
    match e {
        Expr::Value(VariableValue::Alias(name)) => {
            if let Some(v) = vars.get(name) {
                *name = v.id.clone();
            }
        }
        Expr::Mode { collection } => {
            if let Some(c) = vars.collection(collection) {
                *collection = c.id.clone();
            }
        }
        Expr::InMode { variable, mode } => {
            if let Some(v) = vars.get(variable) {
                if let Some(m) = vars.collection_by_id(&v.collection).and_then(|c| c.find_mode(mode)) {
                    *mode = m.id.clone();
                }
                *variable = v.id.clone();
            }
        }
        Expr::Op { args, .. } if depth < MAX_EXPR_DEPTH => args.iter_mut().for_each(|a| canonical_expr(vars, a, depth + 1)),
        _ => {}
    }
}

fn duration(p: &Value) -> Option<u32> {
    num(p, "durationMs").or_else(|| num(p, "duration_ms")).map(|d| d.clamp(0.0, f64::from(MAX_DURATION_MS)) as u32)
}

/// The interaction a command names by its place in the layer's list (`index`).
fn index(cmd: &str, p: &Value) -> Result<usize> {
    let k = req_num(cmd, p, "index")?;
    if !(0.0..1e9).contains(&k) || k.fract() != 0.0 {
        return Err(bad(cmd, "`index` must be a whole number in 0..1e9"));
    }
    Ok(k as usize)
}

/// `proto.interaction.bind`: the variable is checked (it exists and has the type the field takes)
/// before any layer changes; the field takes its value at once.
fn bind(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.interaction.bind";
    let k = index(cmd, p)?;
    let field = string(p, "field").unwrap_or_default();
    let kind = Interaction::bindable(&field).ok_or_else(|| bad(cmd, "field: duration|delay|easing"))?;
    let var = match get(p, "variable") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let doc = s.doc()?;
            let id = super::variables::resolve_strict(cmd, doc, v.as_str().ok_or_else(|| bad(cmd, "variable: a name or id"))?)?;
            if doc.variables.get_by_id(&id).is_none_or(|v| v.kind != kind) {
                return Err(bad(cmd, format!("{field} takes {} variable", noun(kind))));
            }
            Some(id)
        }
    };
    let ids = req_targets(cmd, s, p)?;
    let doc = s.doc_mut()?;
    let mut hit = BTreeSet::new();
    for i in ids {
        let Some(it) = doc.get_mut(i)?.interactions.get_mut(k) else { continue };
        match &var {
            Some(v) => it.bound.insert(field.clone(), v.clone()),
            None => it.bound.remove(&field),
        };
        hit.insert(i);
    }
    if hit.is_empty() {
        return Err(bad(cmd, format!("no interaction {k}")));
    }
    super::styles::apply_bindings_to(doc, Some(&hit));
    ok()
}

/// The delay of a mouse enter, leave, down or up trigger, or the hold time of a key/gamepad press
/// or release (`delayMs`), capped.
fn delay(cmd: &str, p: &Value) -> Result<Option<u32>> {
    match get(p, "delayMs").or_else(|| get(p, "delay_ms")) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match f64_of(v).filter(|d| d.is_finite() && *d >= 0.0) {
            Some(d) => Ok(Some(d.min(f64::from(MAX_DELAY_MS)).round() as u32)),
            None => Err(bad(cmd, "delayMs: milliseconds, 0 or more")),
        },
    }
}

/// A delay only where it applies (mouse enter, leave, down and up; a hold on key/gamepad press and
/// release), and a manual offset only on a manual overlay, within what the player places.
fn settle(it: &mut Interaction) {
    if it.delay_secs() == 0.0 && it.hold_secs() == 0.0 {
        it.delay_ms = 0;
    }
    it.delay_ms = it.delay_ms.min(MAX_DELAY_MS);
    walk_mut(&mut it.actions, &mut |a| {
        if let Action::OpenOverlay { position, offset, .. } = a {
            *offset =
                offset.filter(|o| *position == OverlayPosition::Manual && o.iter().all(|c| c.is_finite())).map(|o| o.map(|c| c.clamp(-1e5, 1e5)));
        }
    });
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.interaction.add";
    let p = &super::proto_actions::with_expressions(cmd, &s.doc()?.variables, p)?;
    let it = if let Some(d) = id(p, "dest")
        && get(p, "action").is_none()
    {
        Interaction {
            trigger: parse(cmd, p, "trigger")?.unwrap_or_default(),
            actions: vec![Action::Navigate { dest: d, preserve_scroll: false }],
            transition: parse(cmd, p, "transition")?.unwrap_or_default(),
            duration_ms: duration(p).unwrap_or(300),
            easing: parse(cmd, p, "easing")?.unwrap_or_default(),
            delay_ms: 0,
            bound: Default::default(),
        }
    } else {
        let trigger: Trigger = parse(cmd, p, "trigger")?.unwrap_or_default();
        let actions: Vec<Action> = match parse::<Vec<Action>>(cmd, p, "actions")? {
            Some(a) if !a.is_empty() => a,
            _ => vec![parse(cmd, p, "action")?.ok_or_else(|| bad(cmd, "`action` required"))?],
        };
        let transition: Transition = parse(cmd, p, "transition")?.unwrap_or_default();
        let easing: Easing = parse(cmd, p, "easing")?.unwrap_or_default();
        Interaction { trigger, actions, transition, duration_ms: duration(p).unwrap_or(300), easing, delay_ms: 0, bound: Default::default() }
    };
    let mut it = it;
    it.delay_ms = delay(cmd, p)?.unwrap_or(0);
    settle(&mut it);
    check_dests(cmd, s, &it)?;
    let mut index = 0;
    let mut flow = None;
    for i in req_targets(cmd, s, p)? {
        super::proto_video::check_trigger(cmd, s.doc()?, i, &it.trigger)?;
        let start = new_flow_start(s.doc()?, i, &it.actions);
        let doc = s.doc_mut()?;
        let n = doc.get_mut(i)?;
        n.interactions.push(it.clone());
        index = n.interactions.len() - 1;
        if let Some(f) = start_first_flow(doc, start)? {
            flow = Some(f);
        }
    }
    let mut out = json!({"index": index});
    if let Some(f) = flow {
        out["flow"] = f;
    }
    Ok(out)
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "proto.interaction.set";
    let p = &super::proto_actions::with_expressions(cmd, &s.doc()?.variables, p)?;
    let k = index(cmd, p)?;
    let whole: Option<Interaction> = parse(cmd, p, "interaction")?;
    let trigger: Option<Trigger> = parse(cmd, p, "trigger")?;
    let action: Option<Action> = parse(cmd, p, "action")?;
    let actions: Option<Vec<Action>> = parse(cmd, p, "actions")?;
    let transition: Option<Transition> = parse(cmd, p, "transition")?;
    let easing: Option<Easing> = parse(cmd, p, "easing")?;
    let dur = duration(p);
    let wait = delay(cmd, p)?;
    let mut hit = false;
    for i in req_targets(cmd, s, p)? {
        let Some(cur) = s.doc()?.get(i)?.interactions.get(k).cloned() else { continue };
        let mut it = whole.clone().unwrap_or(cur);
        if let Some(t) = &trigger {
            it.trigger = t.clone();
        }
        if let Some(a) = &actions {
            it.actions = a.clone();
        }
        if let Some(a) = &action {
            match it.actions.first_mut() {
                Some(slot) => *slot = a.clone(),
                None => it.actions.push(a.clone()),
            }
        }
        if let Some(t) = transition {
            it.transition = t;
        }
        // A value set here sticks: the variable bound to the field would write its own back.
        if let Some(e) = easing {
            it.easing = e;
            it.bound.remove("easing");
        }
        if let Some(d) = dur {
            it.duration_ms = d;
            it.bound.remove("duration");
        }
        if let Some(d) = wait {
            it.delay_ms = d;
            it.bound.remove("delay");
        }
        settle(&mut it);
        if it.actions.is_empty() {
            return Err(bad(cmd, "an interaction needs an action"));
        }
        check_dests(cmd, s, &it)?;
        super::proto_video::check_trigger(cmd, s.doc()?, i, &it.trigger)?;
        let start = new_flow_start(s.doc()?, i, &it.actions);
        let doc = s.doc_mut()?;
        if let Some(slot) = doc.get_mut(i)?.interactions.get_mut(k) {
            *slot = it;
            hit = true;
            start_first_flow(doc, start)?;
        }
    }
    if !hit {
        return Err(bad(cmd, format!("no interaction {k}")));
    }
    ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::id_of;
    use figcraft_doc::proto::{Direction, Overflow, ScrollPosition};

    fn frame(s: &mut Session, x: f64) -> NodeId {
        let r = s.execute("node.create", &json!({"type": "frame", "x": x, "y": 0, "width": 100, "height": 200})).unwrap();
        id_of(&r["id"]).unwrap()
    }

    fn page_flows(s: &Session) -> Vec<Flow> {
        let ds = s.ds().unwrap();
        match &ds.doc.node(ds.page).unwrap().kind {
            NodeKind::Page { flows, .. } => flows.clone(),
            _ => vec![],
        }
    }

    #[test]
    fn add_set_patch_remove() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        let r = s.execute("proto.interaction.add", &json!({"id": a, "dest": b})).unwrap();
        assert_eq!(r["index"], 0);
        let r = s
            .execute(
                "proto.interaction.add",
                &json!({"id": a, "trigger": {"type": "keyPress", "key": "Space"}, "action": {"type": "back"}, "transition": {"type": "moveIn"}, "durationMs": 450, "easing": "bouncy"}),
            )
            .unwrap();
        assert_eq!(r["index"], 1);
        let it = s.doc().unwrap().node(a).unwrap().interactions[1].clone();
        assert_eq!(it.trigger, Trigger::KeyPress { key: "Space".into() });
        assert_eq!(it.transition, Transition::MoveIn { direction: Direction::Left });
        assert_eq!(it.duration_ms, 450);
        assert_eq!(it.easing, Easing::Bouncy);
        // Patch only the transition and easing; the action stays.
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "transition": {"type": "push", "direction": "top"}, "easing": "linear"}))
            .unwrap();
        let it = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert_eq!(it.actions, vec![Action::Navigate { dest: b, preserve_scroll: false }]);
        assert_eq!(it.transition, Transition::Push { direction: Direction::Top });
        assert_eq!(it.easing, Easing::Linear);
        // Overlay action with settings; camelCase accepted.
        s.execute(
            "proto.interaction.set",
            &json!({"id": a, "index": 0, "action": {"type": "openOverlay", "dest": b, "position": "bottomCenter", "closeOnOutside": true, "background": "#00000040"}}),
        )
        .unwrap();
        let it = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        let Action::OpenOverlay { position, close_on_outside, background, .. } = &it.actions[0] else { panic!("{it:?}") };
        assert_eq!(*position, OverlayPosition::BottomCenter);
        assert!(*close_on_outside);
        assert!(background.is_some());
        // Whole replacement round-trips through serde.
        let mut whole = it.clone();
        whole.trigger = Trigger::AfterDelay { ms: 800 };
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "interaction": whole})).unwrap();
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions[0].trigger, Trigger::AfterDelay { ms: 800 });
        // Errors leave the document untouched.
        assert!(s.execute("proto.interaction.set", &json!({"id": a, "index": 9, "easing": "linear"})).is_err());
        assert!(s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "action": {"type": "navigate", "dest": 99999}})).is_err());
        assert!(s.execute("proto.interaction.add", &json!({"id": a, "action": {"type": "navigate", "dest": 99999}})).is_err());
        assert!(s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "actions": []})).is_err());
        assert!(s.execute("proto.interaction.remove", &json!({"id": a, "index": -1})).is_err());
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions.len(), 2);
        s.execute("proto.interaction.remove", &json!({"id": a, "index": 0})).unwrap();
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions.len(), 1);
        assert!(s.undo().unwrap());
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions.len(), 2);
    }

    #[test]
    fn key_triggers_keep_a_hold_time_and_reject_a_bad_one() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        let release = json!({"type": "keyRelease", "key": "Gamepad A"});
        s.execute("proto.interaction.add", &json!({"id": a, "trigger": release, "dest": b, "delayMs": 500})).unwrap();
        let it = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert_eq!(it.trigger, Trigger::KeyRelease { key: "Gamepad A".into() });
        assert!(it.hold_secs() > 0.0, "a release keeps its hold time: {it:?}");
        assert!(figcraft_doc::proto::uses_gamepad(s.doc().unwrap()), "a controller button's release polls controllers too");
        // Turned into a press, it keeps it; past the cap it is capped.
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "trigger": {"type": "keyPress", "key": "A"}, "delayMs": 1e12})).unwrap();
        let it = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert_eq!(it.delay_ms, MAX_DELAY_MS);
        // Negative, not a number or not finite: refused, and the interaction stays as it was.
        for bad in [json!(-1), json!("soon"), json!(-0.5)] {
            assert!(s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "delayMs": bad})).is_err(), "{bad}");
        }
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions[0], it);
        // A click has no hold: the time goes with the key trigger.
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "trigger": {"type": "onClick"}})).unwrap();
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions[0].delay_ms, 0);
    }

    #[test]
    fn timing_follows_bound_variables_through_modes_edits_and_reopening() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        s.execute("variable.createCollection", &json!({"name": "Motion", "modes": ["Calm", "Lively"]})).unwrap();
        s.execute("variable.create", &json!({"collection": "Motion", "name": "speed", "type": "number", "values": {"Calm": 800, "Lively": 150}}))
            .unwrap();
        s.execute("variable.create", &json!({"collection": "Motion", "name": "curve", "type": "easing", "values": {"Calm": "linear", "Lively": {"customBezier": {"x1": 0.2, "y1": 0.0, "x2": 0.1, "y2": 1.0}}}}))
            .unwrap();
        s.execute("proto.interaction.add", &json!({"id": a, "dest": b, "trigger": {"type": "mouseEnter"}, "durationMs": 300})).unwrap();
        let bind = |s: &mut Session, field: &str, var: Value| {
            s.execute("proto.interaction.bind", &json!({"id": a, "index": 0, "field": field, "variable": var}))
        };
        // The variable must exist and have the type the field takes; the field must be one that binds.
        assert!(bind(&mut s, "duration", json!("curve")).is_err());
        assert!(bind(&mut s, "easing", json!("speed")).is_err());
        assert!(bind(&mut s, "transition", json!("speed")).is_err());
        assert!(bind(&mut s, "duration", json!("nothing")).is_err());
        assert!(s.execute("proto.interaction.bind", &json!({"id": a, "index": 3, "field": "duration", "variable": "speed"})).is_err());
        bind(&mut s, "duration", json!("speed")).unwrap();
        bind(&mut s, "delay", json!("speed")).unwrap();
        bind(&mut s, "easing", json!("curve")).unwrap();
        let it = |s: &Session| s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        let calm = it(&s);
        assert_eq!((calm.duration_ms, calm.delay_ms, calm.easing), (800, 800, Easing::Linear), "bound fields take the default mode's values at once");
        // The frame switches to the other mode: the timing follows.
        s.execute("variable.setMode", &json!({"collection": "Motion", "mode": "Lively", "ids": [a]})).unwrap();
        let lively = it(&s);
        assert!(lively.duration_ms < calm.duration_ms && lively.delay_ms < calm.delay_ms);
        assert!(matches!(lively.easing, Easing::CustomBezier { .. }));
        // Editing the variable's value in that mode re-times it too.
        s.execute("variable.set", &json!({"variable": "speed", "mode": "Lively", "value": 400})).unwrap();
        assert_eq!(it(&s).duration_ms, 400);
        // Saved and reopened, the bindings are there and still resolve.
        let path = std::env::temp_dir().join(format!("figcraft-interaction-bind-{}.figcraft", std::process::id()));
        s.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        let mut back = Session::empty();
        back.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        let _ = std::fs::remove_file(&path);
        let reopened = back.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert_eq!(reopened, it(&s));
        back.execute("variable.setMode", &json!({"collection": "Motion", "mode": "Calm", "ids": [a]})).unwrap();
        assert_eq!(back.doc().unwrap().node(a).unwrap().interactions[0].duration_ms, 800);
        // A duration typed in replaces its variable; the others stay bound.
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "durationMs": 120})).unwrap();
        assert_eq!(it(&s).duration_ms, 120);
        assert!(!it(&s).bound.contains_key("duration") && it(&s).bound.contains_key("easing"));
        s.execute("variable.set", &json!({"variable": "speed", "mode": "Lively", "value": 600})).unwrap();
        assert_eq!(it(&s).duration_ms, 120, "an unbound field keeps its own value");
        // Deleting a variable keeps the value it gave; unbinding keeps the value too.
        let shown = it(&s).delay_ms;
        s.execute("variable.delete", &json!({"variable": "speed"})).unwrap();
        assert_eq!((it(&s).delay_ms, it(&s).bound.contains_key("delay")), (shown, false));
        bind(&mut s, "easing", Value::Null).unwrap();
        assert!(it(&s).bound.is_empty());
        assert!(matches!(it(&s).easing, Easing::CustomBezier { .. }));
    }

    /// Two tempos for one number variable: Calm 800, Lively 150.
    fn speed(s: &mut Session) {
        s.execute("variable.createCollection", &json!({"name": "Motion", "modes": ["Calm", "Lively"]})).unwrap();
        s.execute("variable.create", &json!({"collection": "Motion", "name": "speed", "type": "number", "values": {"Calm": 800, "Lively": 150}}))
            .unwrap();
    }

    fn timed(s: &mut Session, id: NodeId, trigger: Value) {
        s.execute("proto.interaction.add", &json!({"id": id, "trigger": trigger, "action": {"type": "back"}})).unwrap();
        s.execute("proto.interaction.bind", &json!({"id": id, "index": 0, "field": "duration", "variable": "speed"})).unwrap();
    }

    #[test]
    fn instances_time_their_interactions_in_their_own_modes_without_overriding() {
        let mut s = Session::new();
        speed(&mut s);
        let card = frame(&mut s, 0.0);
        let r = s.execute("node.create", &json!({"type": "rectangle", "x": 10, "y": 10, "width": 20, "height": 20, "parent": card})).unwrap();
        let button = id_of(&r["id"]).unwrap();
        timed(&mut s, card, json!({"type": "mouseEnter"}));
        timed(&mut s, button, json!({"type": "onClick"}));
        let main = id_of(&s.execute("component.create", &json!({"ids": [card]})).unwrap()["id"]).unwrap();
        let holder = frame(&mut s, 400.0);
        let inst = id_of(&s.execute("instance.create", &json!({"component": main, "parent": holder})).unwrap()["id"]).unwrap();
        s.execute("variable.setMode", &json!({"collection": "Motion", "mode": "Lively", "ids": [holder]})).unwrap();
        let doc = s.doc().unwrap();
        let copy = doc.node(doc.node(inst).unwrap().children[0]).unwrap();
        let (calm, lively) = (doc.node(button).unwrap().interactions[0].duration_ms, copy.interactions[0].duration_ms);
        assert!(lively < calm, "the copy in the instance follows the instance's mode");
        assert!(!copy.overrides.contains("interactions"), "a mode is no edit of the instance: {:?}", copy.overrides);
        // An edit of the main's interaction still reaches the instance.
        s.execute("proto.interaction.set", &json!({"id": button, "index": 0, "easing": "linear"})).unwrap();
        let doc = s.doc().unwrap();
        let copy = doc.node(doc.node(inst).unwrap().children[0]).unwrap();
        assert_eq!((copy.interactions[0].easing, copy.interactions[0].duration_ms), (Easing::Linear, lively));
        // In the presenter, the instance plays the main's own interaction in the instance's mode.
        let mut played = doc.clone();
        crate::proto_run::play_interactions(&mut played);
        let inherited = &played.node(inst).unwrap().interactions;
        assert_eq!(inherited.len(), 1, "{inherited:?}");
        assert_eq!((inherited[0].duration_ms, played.node(main).unwrap().interactions[0].duration_ms), (lively, calm));
    }

    #[test]
    fn a_pasted_interaction_whose_variable_is_gone_keeps_its_timing_unbound() {
        let mut s = Session::new();
        speed(&mut s);
        let a = frame(&mut s, 0.0);
        timed(&mut s, a, json!({"type": "onClick"}));
        s.execute("edit.copy", &json!({"ids": [a]})).unwrap();
        s.execute("variable.deleteCollection", &json!({"collection": "Motion"})).unwrap();
        let r = s.execute("edit.paste", &json!({})).unwrap();
        let pasted = &s.doc().unwrap().node(id_of(&r["ids"][0]).unwrap()).unwrap().interactions[0];
        assert!(pasted.bound.is_empty(), "{:?}", pasted.bound);
        assert_eq!(pasted.duration_ms, 800);
    }

    #[test]
    fn fractional_index_is_rejected() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        s.execute("proto.interaction.add", &json!({"id": a, "dest": b})).unwrap();
        s.execute("proto.interaction.add", &json!({"id": a, "dest": b})).unwrap();
        assert!(s.execute("proto.interaction.remove", &json!({"id": a, "index": 0.5})).is_err());
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions.len(), 2);
        let before = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert!(s.execute("proto.interaction.set", &json!({"id": a, "index": 0.5, "easing": "linear"})).is_err());
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions[0], before);
    }

    #[test]
    fn wiring_two_unconnected_screens_starts_a_flow_undone_with_it() {
        let mut s = Session::new();
        let [a, b, c, d, e] = [0.0, 200.0, 400.0, 600.0, 800.0].map(|x| frame(&mut s, x));
        let starts = |s: &Session| page_flows(s).iter().map(|f| f.start).collect::<Vec<_>>();
        let r = s.execute("proto.interaction.add", &json!({"id": a, "dest": b})).unwrap();
        assert_eq!(r["flow"]["start"], json!(a));
        // Extending the prototype from a connected screen starts nothing.
        let r = s.execute("proto.interaction.add", &json!({"id": b, "dest": c})).unwrap();
        assert!(r.get("flow").is_none());
        // A wire from a layer inside a screen counts for that screen.
        let r = s.execute("node.create", &json!({"type": "rectangle", "parent": d, "x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
        let button = id_of(&r["id"]).unwrap();
        s.execute("proto.interaction.add", &json!({"id": button, "dest": e})).unwrap();
        assert_eq!(starts(&s), [a, d]);
        assert_ne!(page_flows(&s)[0].name, page_flows(&s)[1].name);
        // One undo takes the wire and its flow start.
        assert!(s.undo().unwrap());
        assert_eq!(starts(&s), [a]);
        assert!(s.doc().unwrap().node(button).unwrap().interactions.is_empty());
        // A wire within one screen, or to a screen already in a flow, starts nothing.
        s.execute("proto.interaction.add", &json!({"id": button, "action": {"type": "scrollTo", "dest": d}})).unwrap();
        s.execute("proto.interaction.add", &json!({"id": e, "dest": a})).unwrap();
        assert_eq!(starts(&s), [a]);
    }

    #[test]
    fn an_edit_that_makes_the_first_wire_starts_a_flow_undone_with_it() {
        let mut s = Session::new();
        let [a, b, c] = [0.0, 200.0, 400.0].map(|x| frame(&mut s, x));
        let back = json!({"type": "back"});
        let to = |dest: NodeId| json!({"type": "navigate", "dest": dest});
        s.execute("proto.interaction.add", &json!({"id": a, "action": back})).unwrap();
        assert!(page_flows(&s).is_empty(), "Back leads to no screen");
        s.execute("proto.action.set", &json!({"id": a, "index": 0, "path": [0], "action": to(b)})).unwrap();
        assert_eq!(page_flows(&s).iter().map(|f| f.start).collect::<Vec<_>>(), [a]);
        assert!(s.undo().unwrap());
        assert!(page_flows(&s).is_empty());
        assert_eq!(s.doc().unwrap().node(a).unwrap().interactions[0].actions, [Action::Back]);
        // Editing the whole interaction does the same; re-pointing that wire starts nothing more.
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "action": to(b)})).unwrap();
        s.execute("proto.flow.remove", &json!({"start": a})).unwrap();
        s.execute("proto.interaction.set", &json!({"id": a, "index": 0, "action": to(c)})).unwrap();
        assert!(page_flows(&s).is_empty());
        assert!(s.undo().unwrap() && s.undo().unwrap());
        assert_eq!(page_flows(&s).iter().map(|f| f.start).collect::<Vec<_>>(), [a]);
    }

    #[test]
    fn a_wire_to_a_section_connects_its_screen() {
        let mut s = Session::new();
        let [a, b, inner] = [0.0, 200.0, 1000.0].map(|x| frame(&mut s, x));
        let r = s.execute("node.create", &json!({"type": "section", "x": 900, "y": -100, "width": 400, "height": 400})).unwrap();
        let section = id_of(&r["id"]).unwrap();
        s.execute("node.reparent", &json!({"ids": [inner], "parent": section})).unwrap();
        let r = s.execute("proto.interaction.add", &json!({"id": a, "dest": section})).unwrap();
        assert_eq!(r["flow"]["start"], json!(a), "a section leads to the screen in it");
        // Without its flow, A is still wired: a second wire from it starts nothing.
        s.execute("proto.flow.remove", &json!({"start": a})).unwrap();
        let r = s.execute("proto.interaction.add", &json!({"id": a, "dest": b})).unwrap();
        assert!(r.get("flow").is_none() && page_flows(&s).is_empty(), "{r}");
    }

    #[test]
    fn flows_add_rename_remove() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        let r = s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        assert_eq!(r["name"], "Flow 1");
        // Adding again keeps the existing flow.
        s.execute("proto.flow.add", &json!({"start": a, "name": "Other"})).unwrap();
        assert_eq!(page_flows(&s).len(), 1);
        s.execute("proto.flow.add", &json!({"start": b})).unwrap();
        s.execute("proto.flow.rename", &json!({"start": b, "name": "Checkout", "description": "Pay"})).unwrap();
        let flows = page_flows(&s);
        assert_eq!(flows.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Flow 1", "Checkout"]);
        assert_eq!(flows[1].description, "Pay");
        assert!(flows[1].formatted, "a new flow's description is formatted");
        s.execute("proto.flow.rename", &json!({"start": b, "formatted": false})).unwrap();
        assert!(!page_flows(&s)[1].formatted);
        // Changing the name or the description alone keeps the description's mode.
        s.execute("proto.flow.rename", &json!({"start": b, "name": "Pay", "description": "**Pay**"})).unwrap();
        assert!(!page_flows(&s)[1].formatted);
        assert!(s.execute("proto.flow.rename", &json!({"start": b, "name": "  "})).is_err());
        assert!(s.execute("proto.flow.rename", &json!({"start": 4242, "name": "x"})).is_err());
        // Only top-level frames start flows.
        let r = s.execute("node.create", &json!({"type": "rectangle", "parent": a, "x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
        let child = id_of(&r["id"]).unwrap();
        assert!(s.execute("proto.flow.add", &json!({"start": child})).is_err());
        s.execute("proto.flow.remove", &json!({"start": a})).unwrap();
        assert_eq!(page_flows(&s).len(), 1);
        // A new flow gets an unused default name.
        let r = s.execute("proto.flow.add", &json!({"start": a})).unwrap();
        assert_eq!(r["name"], "Flow 2");
    }

    #[test]
    fn moving_a_flow_start_keeps_the_flow_and_undo_puts_it_back() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        let c = frame(&mut s, 400.0);
        s.execute("proto.flow.add", &json!({"start": a, "name": "Onboarding"})).unwrap();
        s.execute("proto.flow.rename", &json!({"start": a, "description": "First run"})).unwrap();
        s.execute("proto.flow.add", &json!({"start": c})).unwrap();
        let r = s.execute("proto.flow.move", &json!({"start": a, "to": b})).unwrap();
        assert_eq!(r["start"], json!(b));
        let flows = page_flows(&s);
        assert_eq!(flows.len(), 2);
        assert_eq!((flows[0].start, flows[0].name.as_str(), flows[0].description.as_str()), (b, "Onboarding", "First run"));
        // With nothing selected the prototype plays the first flow: now from B.
        s.execute("select.set", &json!({"ids": []})).unwrap();
        s.ui_requests.clear();
        s.execute("proto.present", &json!({})).unwrap();
        assert_eq!(id_of(&s.ui_requests.pop().unwrap().data["start"]), Some(b));
        assert!(s.undo().unwrap());
        assert_eq!(page_flows(&s)[0].start, a);
        // Not onto another flow's start, a layer inside a frame, or from where no flow starts.
        let r = s.execute("node.create", &json!({"type": "rectangle", "parent": b, "x": 205, "y": 5, "width": 10, "height": 10})).unwrap();
        let child = id_of(&r["id"]).unwrap();
        for p in [json!({"start": a, "to": c}), json!({"start": a, "to": child}), json!({"start": b, "to": a})] {
            assert!(s.execute("proto.flow.move", &p).is_err(), "{p}");
        }
        assert_eq!(page_flows(&s).iter().map(|f| f.start).collect::<Vec<_>>(), [a, c]);
    }

    #[test]
    fn present_and_preview_pick_a_top_level_frame() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        let r = s.execute("node.create", &json!({"type": "rectangle", "parent": b, "x": 205, "y": 5, "width": 10, "height": 10})).unwrap();
        let child = id_of(&r["id"]).unwrap();
        let last = |s: &mut Session| {
            let r = s.ui_requests.pop().unwrap();
            s.ui_requests.clear();
            (r.kind, id_of(&r.data["start"]))
        };
        // A layer inside a frame previews its frame; the selection is the default.
        assert_eq!(s.execute("proto.preview", &json!({"start": child})).unwrap()["start"], json!(b));
        assert_eq!(last(&mut s), ("preview".to_string(), Some(b)));
        s.execute("select.set", &json!({"ids": [a]})).unwrap();
        s.execute("proto.present", &json!({})).unwrap();
        assert_eq!(last(&mut s), ("present".to_string(), Some(a)));
        // A start that isn't in a frame is an error, not a silent fallback.
        assert!(s.execute("proto.preview", &json!({"start": 987_654})).is_err());
        s.execute("proto.closePreview", &json!({})).unwrap();
        assert_eq!(last(&mut s).0, "preview.close");
    }

    #[test]
    fn settings_for_another_page_leave_the_page_on_screen_and_its_selection() {
        let mut s = Session::new();
        let first = s.page().unwrap();
        let r = s.execute("page.add", &json!({"name": "Second"})).unwrap();
        let second = id_of(&r["id"]).unwrap();
        s.execute("page.select", &json!({"id": second})).unwrap();
        let a = frame(&mut s, 0.0);
        s.execute("select.set", &json!({"ids": [a]})).unwrap();
        let device = |s: &Session, page| match &s.doc().unwrap().node(page).unwrap().kind {
            NodeKind::Page { prototype, .. } => prototype.device.clone(),
            _ => String::new(),
        };
        let shown = device(&s, second);
        let r = s.execute("proto.settings", &json!({"page": first, "device": "iPhone 17"})).unwrap();
        assert_eq!(r["device"], "iPhone 17");
        assert_eq!(device(&s, first), "iPhone 17");
        assert_eq!(device(&s, second), shown);
        let editor = |s: &Session| (s.ds().unwrap().page, s.ds().unwrap().selection.clone());
        assert_eq!(editor(&s), (second, vec![a]));
        assert!(s.undo().unwrap());
        assert_ne!(device(&s, first), "iPhone 17");
        assert_eq!(editor(&s), (second, vec![a]), "undo leaves the editor where it is");
        // Only a page takes them.
        assert!(s.execute("proto.settings", &json!({"page": a, "device": "iPhone 17"})).is_err());
        assert!(s.execute("proto.settings", &json!({"page": "x"})).is_err());
    }

    #[test]
    fn navigate_can_preserve_scroll() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        let b = frame(&mut s, 200.0);
        s.execute("proto.interaction.add", &json!({"id": a, "action": {"type": "navigate", "dest": b, "preserveScroll": true}})).unwrap();
        let it = s.doc().unwrap().node(a).unwrap().interactions[0].clone();
        assert_eq!(it.actions, vec![Action::Navigate { dest: b, preserve_scroll: true }]);
        // Off is the default and isn't written out.
        let off = serde_json::to_value(Action::Navigate { dest: b, preserve_scroll: false }).unwrap();
        assert!(off.get("preserve_scroll").is_none(), "{off}");
    }

    #[test]
    fn scroll_props_via_node_set() {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0);
        s.execute("node.set", &json!({"id": a, "props": {"overflow": "vertical", "scrollPosition": "fixed"}})).unwrap();
        let n = s.doc().unwrap().node(a).unwrap().clone();
        assert_eq!(n.overflow, Overflow::Vertical);
        assert_eq!(n.scroll_position, ScrollPosition::Fixed);
    }
}
