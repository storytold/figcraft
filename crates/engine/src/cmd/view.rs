//! View menu, preferences and tools. View state is per document and drivable like everything else.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use super::{CommandSpec, ok};
use crate::params::{boolean, get, num, num_or, req_index, req_num, req_string, string};
use crate::tools::ToolId;
use crate::{EngineError, Result, Session, ViewState, bad, spec};

/// The active document's view state, for changing it.
fn view(s: &mut Session) -> Result<&mut ViewState> {
    Ok(&mut s.ds_mut()?.view)
}

/// Set one of a view's on/off settings from `on`, or toggle it when `on` is absent.
fn flag(s: &mut Session, p: &Value, f: fn(&mut ViewState) -> &mut bool) -> Result<Value> {
    let v = view(s)?;
    let slot = f(v);
    *slot = boolean(p, "on").unwrap_or(!*slot);
    Ok(json!({"on": *slot}))
}

/// One of a view's on/off settings.
type Slot = fn(&mut ViewState) -> &mut bool;

/// The View menu's on/off toggles (Pixel preview, with its scale, has its own command), and
/// whether the preferences keep each: files opened or made later start with the kept ones. Outline
/// modes and the sRGB soft-proof stay with their file, so a new file never opens in one.
const TOGGLES: &[(&str, Slot, bool)] = &[
    ("view.pixelGrid", |v| &mut v.pixel_grid, true),
    ("view.layoutGrids", |v| &mut v.layout_grids, true),
    ("view.rulers", |v| &mut v.rulers, true),
    ("view.slices", |v| &mut v.show_slices, true),
    ("view.comments", |v| &mut v.comments, true),
    ("view.multiplayerCursors", |v| &mut v.multiplayer_cursors, true),
    ("view.outlines", |v| &mut v.outlines, false),
    ("view.outlinesSelection", |v| &mut v.outlines_selection, false),
    ("view.outlinesHiddenLayers", |v| &mut v.outline_hidden, true),
    ("view.outlinesObjectBounds", |v| &mut v.outline_bounds, true),
    ("view.maskOutlines", |v| &mut v.mask_outlines, true),
    ("view.frameOutlines", |v| &mut v.frame_outlines, true),
    ("view.proofSrgb", |v| &mut v.proof_srgb, false),
    ("view.snapGeometry", |v| &mut v.snap_geometry, true),
    ("view.snapObjects", |v| &mut v.snap_objects, true),
    ("view.snapPixel", |v| &mut v.snap_pixel, true),
    // A working mode of the file's window, not a View menu item: it ends with the window.
    ("component.multiEditVariants", |v| &mut v.variant_multi_edit, false),
];

/// View toggle `id`: the file's view changes, and the preferences remember a kept one.
pub(super) fn toggle(s: &mut Session, p: &Value, id: &str) -> Result<Value> {
    let Some(&(_, f, keep)) = TOGGLES.iter().find(|(k, ..)| *k == id) else { return Err(bad(id, "not a View toggle")) };
    let r = flag(s, p, f)?;
    if keep && let Some(on) = r.get("on").and_then(Value::as_bool) {
        s.prefs.view.insert(id.to_string(), on);
    }
    Ok(r)
}

/// Set `v`'s View toggles to the ones the preferences keep (the others stay as they are).
pub(crate) fn apply_kept(prefs: &crate::Prefs, v: &mut ViewState) {
    for (id, f, _) in TOGGLES.iter().filter(|t| t.2) {
        if let Some(on) = prefs.view.get(*id) {
            *f(v) = *on;
        }
    }
    v.pixel_grid_size = prefs.pixel_grid_size.clamp(1, ViewState::MAX_PIXEL_GRID_SIZE);
}

/// `view.pixelGridSize`: the pixel grid's cell, a whole number of page pixels from 1 to
/// [`ViewState::MAX_PIXEL_GRID_SIZE`]; the preferences keep it for files opened later, also with
/// no file open (Preferences on the home screen). Anything else is refused and changes nothing.
fn pixel_grid_size(s: &mut Session, p: &Value) -> Result<Value> {
    let max = ViewState::MAX_PIXEL_GRID_SIZE;
    let Some(size) = p.get("size").and_then(crate::view_state::valid_grid_size) else {
        return Err(bad("view.pixelGridSize", format!("`size` must be a whole number from 1 to {max}")));
    };
    if let Ok(v) = view(s) {
        v.pixel_grid_size = size;
    }
    if s.prefs.pixel_grid_size != size {
        s.prefs.pixel_grid_size = size;
        s.prefs_unsaved = true;
    }
    Ok(json!({"size": size}))
}

/// Reads one of the preferences' on/off settings.
type PrefRead = fn(&crate::Prefs) -> bool;

/// The preferences' on/off settings, read for the menus' check marks.
const PREF_TOGGLES: &[(&str, PrefRead)] = &[
    ("view.autoHideNavBar", |p| p.nav_bar_auto_hide),
    ("pref.keepTool", |p| p.keep_tool),
    ("pref.shapeColorFromSelection", |p| p.shape_color_from_selection),
    ("pref.showNewMasks", |p| p.show_new_masks),
    ("pref.highlightHover", |p| p.highlight_on_hover),
    ("pref.importAssetsAsGroups", |p| p.import_assets_as_groups),
    ("pref.renameDuplicates", |p| p.rename_duplicates),
    ("pref.showDimensions", |p| p.show_dimensions),
    ("pref.numberKeysOpacity", |p| p.number_keys_opacity),
    ("pref.liveDrag", |p| p.live_drag),
    ("pref.scrollWheelZoom", |p| p.scroll_wheel_zoom),
    ("pref.invertZoom", |p| p.invert_zoom),
    ("pref.wheelStepsFields", |p| p.wheel_steps_fields),
    ("pref.reduceMotion", |p| p.reduce_motion),
    ("pref.autoSave", |p| p.auto_save),
    ("pref.startOnHome", |p| p.start_on_home),
    ("pref.keepUnsaved", |p| p.keep_unsaved),
    ("pref.followSpotlight", |p| p.follow_spotlight),
];

/// Whether the View or Preferences menu's toggle `id` is on (the menus show a check mark); `None` for a command
/// that isn't one.
pub fn checked(s: &Session, id: &str) -> Option<bool> {
    if let Some((_, on)) = PREF_TOGGLES.iter().find(|(k, _)| *k == id) {
        return Some(on(&s.prefs));
    }
    let mut v = s.ds().ok()?.view.clone();
    if id == "view.pixelPreview" {
        return Some(v.pixel_preview);
    }
    TOGGLES.iter().find(|(k, ..)| *k == id).map(|(_, f, _)| *f(&mut v))
}

/// Pixel preview: toggles, or turns on at a resolution of 1x or 2x.
fn pixel_preview(s: &mut Session, p: &Value) -> Result<Value> {
    let scale = match p.get("scale") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_u64() {
            Some(k @ (1 | 2)) => Some(k as u8),
            _ => return Err(bad("view.pixelPreview", "`scale` must be 1 or 2")),
        },
    };
    let v = view(s)?;
    if let Some(k) = scale {
        v.pixel_scale = k;
    }
    v.pixel_preview = boolean(p, "on").unwrap_or(scale.is_some() || !v.pixel_preview);
    Ok(json!({"on": v.pixel_preview, "scale": v.pixel_scale}))
}

/// Fit the page unless the caller prefers a selection and there is one to fit.
fn zoom_fit(s: &mut Session, prefer_selection: bool) -> Result<Value> {
    let ds = s.ds_mut()?;
    if !(prefer_selection && ds.zoom_to_selection())
        && let Some(bounds) = ds.doc.page_content_bounds(ds.page)
    {
        ds.view.fit(bounds, 256.0);
    }
    Ok(json!({"zoom": ds.view.zoom}))
}

/// Zoom the active document to `z` about the view's centre, keeping that point in place.
fn zoom_to(s: &mut Session, z: f64) -> Result<Value> {
    let v = view(s)?;
    let c = (v.cx, v.cy);
    v.set_zoom_at(z, c);
    Ok(json!({"zoom": v.zoom}))
}

/// How far an arrow key pans the view with nothing selected (screen pixels). Measured in Figma at
/// 100% zoom: about 64 px (62-64 in two trials, +/-3 px).
pub const PAN_STEP_PX: f64 = 64.0;

/// Shift multiplies the arrow pan by this much (Figma: about 320 px, five steps).
pub const PAN_BIG_STEPS: f64 = 5.0;

/// `view.pan`: the arrow keys with nothing selected move the view by keyboard steps.
fn pan(s: &mut Session, p: &Value) -> Result<Value> {
    let step = if boolean(p, "big").unwrap_or(false) { PAN_STEP_PX * PAN_BIG_STEPS } else { PAN_STEP_PX };
    let dir = |k| num(p, k).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-100.0, 100.0) * step;
    let (dx, dy) = (dir("dx"), dir("dy"));
    let v = view(s)?;
    // Scrolling moves the content; panning right shows what is to the right.
    v.scroll(-dx, -dy, false);
    Ok(json!({"cx": v.cx, "cy": v.cy}))
}

/// Figma's zoom steps.
const STEPS: &[f64] = &[0.02, 0.03, 0.06, 0.13, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0];

/// The next zoom step above (`up`) or below `z` in Figma's fixed steps.
fn step(z: f64, up: bool) -> f64 {
    if up {
        STEPS.iter().copied().find(|s| *s > z * 1.001).unwrap_or(256.0)
    } else {
        STEPS.iter().rev().copied().find(|s| *s < z * 0.999).unwrap_or(0.02)
    }
}

/// The zoom tool: a click zooms a step in (or out) about the clicked point, a dragged area fills
/// the view.
fn zoom_at(s: &mut Session, p: &Value) -> Result<Value> {
    let (Some(x), Some(y)) = (num(p, "x").filter(|v| v.is_finite()), num(p, "y").filter(|v| v.is_finite())) else {
        return Err(bad("view.zoomAt", "`x` and `y` (page coordinates) are required"));
    };
    let v = view(s)?;
    match (num(p, "width"), num(p, "height")) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
            v.fit(figcraft_geom::Rect::new(x, y, x + w, y + h), ViewState::MAX_ZOOM);
        }
        _ => {
            let z = step(v.zoom, !boolean(p, "out").unwrap_or(false));
            v.set_zoom_at(z, (x, y));
        }
    }
    Ok(json!({"zoom": v.zoom, "cx": v.cx, "cy": v.cy}))
}

/// Select and fit the next (`dir` 1) or previous (-1) top-level frame on the page.
fn zoom_frame(s: &mut Session, dir: i64) -> Result<Value> {
    let ds = s.ds()?;
    let frames = ds.doc.top_frames(ds.page);
    if frames.is_empty() {
        return ok();
    }
    let cur = ds.selection.first().and_then(|i| ds.doc.top_level_frame(*i)).and_then(|f| frames.iter().position(|x| *x == f));
    let n = frames.len() as i64;
    let next = match cur {
        Some(c) => (c as i64 + dir).rem_euclid(n) as usize,
        None => 0,
    };
    let Some(f) = frames.get(next).copied() else { return ok() };
    let b = ds.doc.world_bounds(f).unwrap_or_default();
    let ds = s.ds_mut()?;
    ds.selection = vec![f];
    ds.view.fit(b, 256.0);
    Ok(json!({"frame": f}))
}

/// Move to the next (`dir` 1) or previous (-1) page, skipping dividers, and fit it.
fn page_step(s: &mut Session, dir: i64) -> Result<Value> {
    let ds = s.ds()?;
    let pages = &ds.doc.pages;
    let i = pages.iter().position(|p| *p == ds.page).unwrap_or(0) as i64;
    let n = pages.len() as i64;
    // Dividers never open: step over them, and stay put when only dividers lie ahead.
    let mut next = i + dir;
    let pg = loop {
        let page = usize::try_from(next).ok().and_then(|k| pages.get(k).copied());
        match page {
            Some(p) if !ds.doc.is_divider(p) => break p,
            Some(_) if dir != 0 && next >= 0 && next < n => next += dir,
            _ => break ds.page,
        }
    };
    let ds = s.ds_mut()?;
    ds.open_page(pg);
    ds.selection.clear();
    Ok(json!({"page": pg}))
}

/// Ask the UI to open or toggle the panel or dialog named `kind`.
fn ui(s: &mut Session, kind: &str) -> Result<Value> {
    s.request_ui(kind, json!({}));
    ok()
}

/// Move the keyboard `step` regions on (toolbar, layers, canvas, properties): the UI does it.
fn region(s: &mut Session, step: i64) -> Result<Value> {
    s.request_ui("focus.region", json!({"step": step}));
    ok()
}

/// Step the interface size through the Preferences sizes: `dir` 1 up, -1 down, 0 back to the
/// system's size (1). At an end it stays. Kept at once, as a size picked in Preferences is.
fn ui_scale_step(s: &mut Session, dir: i32) -> Result<Value> {
    let now = s.prefs.ui_scale;
    let next = match dir {
        0 => 1.0,
        1 => crate::UI_SCALE_SIZES.iter().copied().find(|v| *v > now + 1e-9).unwrap_or(now),
        _ => crate::UI_SCALE_SIZES.iter().rev().copied().find(|v| *v < now - 1e-9).unwrap_or(now),
    };
    if (next - now).abs() > 1e-9 {
        s.prefs.ui_scale = next;
        s.prefs_unsaved = true;
    }
    Ok(json!({"scale": s.prefs.ui_scale}))
}

/// Set one of the preferences' on/off settings from `on`, or toggle it when `on` is absent.
fn pref(s: &mut Session, p: &Value, f: fn(&mut crate::Prefs) -> &mut bool) -> Result<Value> {
    let slot = f(&mut s.prefs);
    *slot = boolean(p, "on").unwrap_or(!*slot);
    Ok(json!({"on": *slot}))
}

fn kept_bool_pref(s: &mut Session, p: &Value, cmd: &str, field: fn(&mut crate::Prefs) -> &mut bool) -> Result<Value> {
    if p.get("on").is_some() && boolean(p, "on").is_none() {
        return Err(bad(cmd, "`on` must be true or false"));
    }
    s.prefs_unsaved = true;
    pref(s, p, field)
}

/// Whether `url` is a server address the preferences keep: `ws://` or `wss://`, without a query or
/// key (they are saved as text) and nothing a link could hide.
fn server_address(url: &str) -> bool {
    (url.starts_with("ws://") || url.starts_with("wss://"))
        && url.len() <= 500
        && !url.contains(|c: char| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
}

/// The most servers agents may be allowed to reach.
const MAX_AGENT_SERVERS: usize = 32;

/// `pref.agents`: the agent settings, changed by the keys given. A request confined to automation
/// roots (every agent's request in the open window is), or arriving over the control channel at
/// all ([`crate::file_access::automated`]), may read them but not change them: letting agents in
/// and widening their folders or servers is the person's choice.
fn pref_agents(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pref.agents";
    const KEYS: [&str; 7] = ["connectAgents", "allowAgentControl", "controlPort", "readRoot", "writeRoot", "whenAppClosed", "allowedServers"];
    let given = match p {
        Value::Null => serde_json::Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Err(bad(CMD, "the parameters are an object")),
    };
    if let Some(unknown) = given.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(bad(CMD, format!("unknown agent setting `{unknown}` ({})", KEYS.join(", "))));
    }
    let mut next = s.prefs.agents.clone();
    let mut connect = s.prefs.connect_agents;
    if let Some(v) = given.get("connectAgents") {
        connect = Some(v.as_bool().ok_or_else(|| bad(CMD, "connectAgents is true or false"))?);
    }
    if let Some(v) = given.get("allowAgentControl") {
        next.allow_agent_control = v.as_bool().ok_or_else(|| bad(CMD, "allowAgentControl is true or false"))?;
    }
    if let Some(port) = given.get("controlPort") {
        next.control_port = port
            .as_u64()
            .filter(|p| *p <= u64::from(u16::MAX))
            .and_then(|p| u32::try_from(p).ok())
            .ok_or_else(|| bad(CMD, "controlPort is a port from 0 to 65535"))?;
    }
    for (key, slot) in [("readRoot", &mut next.read_root), ("writeRoot", &mut next.write_root)] {
        if let Some(v) = given.get(key) {
            let folder =
                v.as_str().filter(|f| f.len() <= 4096 && !f.contains(char::is_control)).ok_or_else(|| bad(CMD, format!("{key} is a folder path")))?;
            *slot = folder.to_string();
        }
    }
    if let Some(v) = given.get("whenAppClosed") {
        next.when_app_closed = v
            .as_str()
            .and_then(crate::WhenAppClosed::parse)
            .ok_or_else(|| bad(CMD, format!("whenAppClosed is one of {}", crate::WhenAppClosed::NAMES.join(", "))))?;
    }
    let mut servers = s.prefs.agent_servers.clone();
    if let Some(v) = given.get("allowedServers") {
        const WHAT: &str = "allowedServers is a list of ws:// or wss:// server addresses without a query or key";
        let list = v.as_array().filter(|l| l.len() <= MAX_AGENT_SERVERS).ok_or_else(|| bad(CMD, WHAT))?;
        servers = Vec::with_capacity(list.len());
        for (i, v) in list.iter().enumerate() {
            // Lowercased only for the check: the scheme reads in any case, as `--automation-allow-server` reads it.
            let url = v.as_str().map(str::trim).filter(|u| server_address(&u.to_ascii_lowercase())).ok_or_else(|| bad(CMD, WHAT))?;
            // Read as the allowlist reads it, so a host or port it can't use is refused now, not kept unmatched.
            match figcraft_collab::address::Address::split(url) {
                Err(why) => return Err(bad(CMD, format!("allowedServers entry {}: {why}", i + 1))),
                Ok(a) if !figcraft_collab::address::safe_path(a.path) => {
                    return Err(bad(CMD, format!("allowedServers entry {}: the address's path has a `.` or `..` part", i + 1)));
                }
                Ok(_) => {}
            }
            if !servers.iter().any(|kept| kept == url) {
                servers.push(url.to_string());
            }
        }
    }
    if next != s.prefs.agents || servers != s.prefs.agent_servers || connect != s.prefs.connect_agents {
        // Covers the agent link, `--control`/`--attach` and the in-app agent, roots or none: an
        // agent never grants or keeps its own permission (`connectAgents`, the port, the folders).
        if crate::file_access::automated() {
            return Err(bad(CMD, "agents can't change the agent settings: the person sets them in Preferences"));
        }
        s.prefs.agents = next;
        s.prefs.agent_servers = servers;
        if connect != s.prefs.connect_agents {
            s.prefs.connect_agents = connect;
            s.prefs.connect_agents_at = Some(crate::cmd::facilitate::now_ms());
        }
        // Kept at once: `figcraft-cli mcp` reads them from the saved preferences.
        s.prefs_unsaved = true;
    }
    let mut answer = serde_json::to_value(&s.prefs.agents).map_err(|e| bad(CMD, e.to_string()))?;
    answer["allowedServers"] = json!(s.prefs.agent_servers);
    answer["connectAgents"] = json!(crate::agents_consent(s.prefs.connect_agents));
    Ok(answer)
}

/// Switch the tool, unless the file is read-only and this tool needs editing.
pub(crate) fn tool(s: &mut Session, t: ToolId) -> Result<Value> {
    // A file you can't edit now (view only, or on its way to a server): moving around only, and
    // commenting with a comment link.
    if let Some(why) = s.active_read_only().filter(|why| !crate::live::tool_left(why, t)) {
        return Err(EngineError::Disabled(format!("tool.{}", t.id()), why.into()));
    }
    s.set_tool(t);
    Ok(json!({"tool": t.id()}))
}

/// Shift+T and choosing the Annotation tool: with a layer selected (or named by `id`/`ids`) the UI
/// is asked for its note at once; in the tool, a press on a layer selects it and asks (the engine
/// never writes the note). A named target is checked first: one that isn't a layer in the document
/// is an error and the tool stays as it was.
fn annotation(s: &mut Session, p: &Value) -> Result<Value> {
    let named = p.get("id").is_some_and(|v| !v.is_null()) || p.get("ids").is_some_and(|v| !v.is_null());
    let first = crate::params::targets(s, p).into_iter().find(|i| s.doc().is_ok_and(|d| d.node(*i).is_some_and(|n| !n.is_page())));
    if named && first.is_none() {
        return Err(bad("tool.annotation", "`id` must name a layer in this document (not a page)".to_string()));
    }
    let r = tool(s, ToolId::Annotation)?;
    if let Some(id) = first {
        if named {
            crate::cmd::edit::select_and_page(s, vec![id])?;
        }
        s.request_ui("annotation.new", json!({"id": id}));
    }
    Ok(r)
}

/// The View menu's commands and their parameters.
pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!("view.zoomIn", "Zoom in", "{}", false, |s, _| {
            let z = view(s)?.zoom;
            zoom_to(s, step(z, true))
        }),
        spec!("view.zoomOut", "Zoom out", "{}", false, |s, _| {
            let z = view(s)?.zoom;
            zoom_to(s, step(z, false))
        }),
        spec!("view.zoom100", "Zoom to 100%", "{}", false, |s, _| zoom_to(s, 1.0)),
        spec!("view.zoom50", "Zoom to 50%", "{}", false, |s, _| zoom_to(s, 0.5)),
        spec!("view.zoom200", "Zoom to 200%", "{}", false, |s, _| zoom_to(s, 2.0)),
        spec!("view.zoomFit", "Zoom to fit", "{}", false, |s, _| zoom_fit(s, false)),
        spec!("view.zoomSelectionOrFit", "Zoom to selection or fit", "{}", false, |s, _| zoom_fit(s, true)),
        spec!("view.zoomSelection", "Zoom to selection", "{}", false, |s, _| {
            let ds = s.ds_mut()?;
            ds.zoom_to_selection();
            Ok(json!({"zoom": ds.view.zoom}))
        }),
        spec!(
            "view.set",
            "Set view",
            "{zoom?, cx?, cy? (page coordinate at the centre), vw?, vh? (viewport size), bottomInset? (height of the strip the bottom toolbar covers)}",
            false,
            |s, p| {
                let v = view(s)?;
                if let Some(z) = num(p, "zoom") {
                    v.zoom = z.clamp(ViewState::MIN_ZOOM, ViewState::MAX_ZOOM);
                }
                v.cx = num_or(p, "cx", v.cx);
                v.cy = num_or(p, "cy", v.cy);
                if let Some(w) = num(p, "vw") {
                    v.vw = w.clamp(10.0, 20000.0);
                }
                if let Some(h) = num(p, "vh") {
                    v.vh = h.clamp(10.0, 20000.0);
                }
                if let Some(i) = num(p, "bottomInset") {
                    v.bottom_inset = i.clamp(0.0, 20000.0);
                }
                Ok(serde_json::to_value(&*v).unwrap_or(Value::Null))
            }
        ),
        spec!(
            "view.zoomAt",
            "Zoom tool",
            "{x, y (page point kept in place), out? (zoom out a step), width?, height? (an area to fit instead)}",
            false,
            zoom_at
        ),
        spec!("view.get", "Get view", "{}", false, |s, _| Ok(serde_json::to_value(&s.ds()?.view).unwrap_or(Value::Null))),
        spec!("view.prevFrame", "Zoom to previous frame", "{}", false, |s, _| zoom_frame(s, -1)),
        spec!("view.nextFrame", "Zoom to next frame", "{}", false, |s, _| zoom_frame(s, 1)),
        spec!("view.prevPage", "Previous page", "{}", false, |s, _| page_step(s, -1)),
        spec!("view.nextPage", "Next page", "{}", false, |s, _| page_step(s, 1)),
        spec!("view.pixelGrid", "Pixel grid", "{on?}", false, |s, p| toggle(s, p, "view.pixelGrid")),
        spec!(
            "view.pixelGridSize",
            "Pixel grid size",
            "{size (whole page pixels, 1 to 1000)}  the pixel grid draws a line every `size` pixels and Snap to pixel grid lands on its multiples; kept in the preferences → {size}",
            false,
            pixel_grid_size
        ),
        spec!("view.layoutGrids", "Layout grids", "{on?}", false, |s, p| toggle(s, p, "view.layoutGrids")),
        spec!("view.rulers", "Rulers", "{on?}", false, |s, p| toggle(s, p, "view.rulers")),
        spec!("view.slices", "Slices", "{on?}", false, |s, p| toggle(s, p, "view.slices")),
        spec!("view.comments", "Comments", "{on?}", false, |s, p| toggle(s, p, "view.comments")),
        spec!("view.multiplayerCursors", "Multiplayer cursors", "{on?}  others' cursors in a live session", false, |s, p| {
            toggle(s, p, "view.multiplayerCursors")
        }),
        spec!("view.pan", "Pan the view", "{dx, dy (arrow-key steps, e.g. 1 or -1), big? (five times as far, like Shift)}", false, pan),
        spec!("view.outlines", "Outlines", "{on?}", false, |s, p| toggle(s, p, "view.outlines")),
        spec!("view.outlinesSelection", "Outlines for selection", "{on?}  outline mode for the selected layers only", false, |s, p| {
            toggle(s, p, "view.outlinesSelection")
        }),
        spec!(
            "view.outlinesHiddenLayers",
            "Include hidden layers in outlines",
            "{on?}  outline mode (and outlines for the selection) outlines hidden layers too; they can be clicked there",
            false,
            |s, p| { toggle(s, p, "view.outlinesHiddenLayers") }
        ),
        spec!(
            "view.outlinesObjectBounds",
            "Include object bounds in outlines",
            "{on?}  outline mode also draws each layer's box (groups, text, vectors); a click on a box's edge picks its layer",
            false,
            |s, p| { toggle(s, p, "view.outlinesObjectBounds") }
        ),
        spec!("view.maskOutlines", "Mask outlines", "{on?}", false, |s, p| toggle(s, p, "view.maskOutlines")),
        spec!("view.pixelPreview", "Pixel preview", "{on?, scale? (1|2: rendered pixels per page pixel; turns it on)}", false, pixel_preview),
        spec!("view.frameOutlines", "Frame outlines", "{on?}", false, |s, p| toggle(s, p, "view.frameOutlines")),
        spec!(
            "view.proofSrgb",
            "Soft-proof sRGB",
            "{on?}  mark the colours of a Display P3 file that sRGB screens and files can't show",
            false,
            |s, p| { toggle(s, p, "view.proofSrgb") }
        ),
        spec!("view.snapGeometry", "Snap to geometry", "{on?}", false, |s, p| toggle(s, p, "view.snapGeometry")),
        spec!("view.snapObjects", "Snap to objects", "{on?}", false, |s, p| toggle(s, p, "view.snapObjects")),
        spec!("view.snapPixel", "Snap to pixel grid", "{on?}", false, |s, p| toggle(s, p, "view.snapPixel")),
        spec!("view.toggleUi", "Show/Hide UI", "{on?}", false, |s, p| flag(s, p, |v| &mut v.ui_hidden)),
        spec!(
            "view.minimize",
            "Minimize the interface",
            "{on?}  collapses the navigation bar and both sidebars and keeps the toolbar (Shift+Cmd/Ctrl+\\, the Minimize button by the file name); the right sidebar shows while something is selected",
            false,
            |s, p| flag(s, p, |v| &mut v.ui_minimized)
        ),
        spec!(
            "view.autoHideNavBar",
            "Auto-hide navigation bar",
            "{on?}  hides the icon bar at the window's edge (Main menu, File, Assets, Variables): the canvas takes its width, and the bar shows over the layers panel while the pointer is at that edge; kept in the preferences → {on}",
            false,
            |s, p| {
                s.prefs_unsaved = true;
                pref(s, p, |x| &mut x.nav_bar_auto_hide)
            }
        ),
        spec!("view.fullscreen", "Full screen", "{on?}  the window fills the screen (the desktop app; a no-op headless)", false, |s, p| {
            s.request_ui("window.fullscreen", json!({"on": boolean(p, "on")}));
            ok()
        }),
        spec!("view.layers", "Layers panel", "{}", false, |s, _| ui(s, "panel.layers")),
        spec!("view.assets", "Assets panel", "{}", false, |s, _| ui(s, "panel.assets")),
        spec!("view.design", "Design panel", "{}", false, |s, _| ui(s, "panel.design")),
        spec!("view.prototype", "Prototype panel", "{}", false, |s, _| ui(s, "panel.prototype")),
        spec!("view.designPrototype", "Switch between Design and Prototype", "{}", false, |s, _| ui(s, "panel.designPrototype")),
        spec!("view.devMode", "Developer Mode", "{}", false, |s, _| ui(s, "panel.devMode")),
        spec!("view.leftSidebar", "Show/Hide left sidebar", "{}", false, |s, _| ui(s, "panel.leftSidebar")),
        spec!(
            "view.panelWidths",
            "Reset panel widths",
            "{left?, right? (the panels' widths in pixels, kept within their limits)}  without either, both go back to their default width (a double-click on a panel's edge does it for that panel)",
            false,
            |s, p| {
                let width = |k| num(p, k).filter(|w| w.is_finite()).map(|w| w.clamp(0.0, 10_000.0));
                s.request_ui("panel.widths", json!({"left": width("left"), "right": width("right")}));
                ok()
            }
        ),
        // Several windows: the desktop app opens and focuses them (no-ops headless and in the browser).
        spec!(
            "window.new",
            "New window",
            "{path?, index?}  a new window with a new file, the file at `path`, or open file `index` moved into it",
            false,
            |s, p| {
                let index = if num(p, "index").is_some() { Some(req_index("window.new", p, "index")?) } else { None };
                s.request_ui("window.new", json!({"path": string(p, "path"), "index": index}));
                ok()
            }
        ),
        spec!("window.focus", "Bring window to front", "{id}  a window id (control channel `window.list`)", false, |s, p| {
            let id = req_index("window.focus", p, "id")?;
            s.request_ui("window.focus", json!({"id": id}));
            ok()
        }),
        spec!("view.nextRegion", "Focus next region", "{}", false, |s, _| region(s, 1)),
        spec!("view.previousRegion", "Focus previous region", "{}", false, |s, _| region(s, -1)),
        spec!(
            "view.contextMenu",
            "Show context menu",
            "{}  the selection's context menu at its layer row (when the layers panel has the keyboard) or on the canvas; the menu takes the keyboard",
            false,
            |s, _| ui(s, "contextMenu")
        ),
        spec!("view.themeLight", "Light theme", "{}", false, |s, _| {
            s.prefs.theme = "light".into();
            ok()
        }),
        spec!("view.themeDark", "Dark theme", "{}", false, |s, _| {
            s.prefs.theme = "dark".into();
            ok()
        }),
        spec!("view.themeSystem", "Follow system theme", "{}", false, |s, _| {
            s.prefs.theme = "system".into();
            ok()
        }),
        spec!(
            "pref.accentColor",
            "Accent color",
            "{color? (green|blue|purple|orange|default, or a hex colour #RRGGBB or #RGB; omit: just read it)} → {color (#RRGGBB), preset (its name, or null for another colour)}: the interface's colour for selection, focus, active tools and primary buttons; the light and dark themes each take a readable shade of it; collaborators' colours are unchanged",
            false,
            |s, p| {
                const CMD: &str = "pref.accentColor";
                if get(p, "color").is_some() {
                    let color = req_string(CMD, p, "color")?;
                    let accent = crate::parse_accent(&color).ok_or_else(|| {
                        bad(
                            CMD,
                            format!(
                                "`{}` is not a colour: give green, blue, purple, orange, default or a hex colour such as #0D99FF",
                                color.chars().take(40).collect::<String>()
                            ),
                        )
                    })?;
                    if accent != s.prefs.accent {
                        s.prefs.accent = accent;
                        // Kept at once, like the other preferences a command changes.
                        s.prefs_unsaved = true;
                    }
                }
                let color = if s.prefs.accent.is_empty() { crate::DEFAULT_ACCENT } else { s.prefs.accent.as_str() };
                let preset = crate::ACCENT_PRESETS.iter().find(|(_, hex)| *hex == color).map(|(name, _)| *name);
                Ok(json!({"color": color, "preset": preset}))
            }
        ),
        spec!(
            "pref.toolForeground",
            "Share and tool color",
            "{color? (auto or hex #RRGGBB or #RGB)} → {color}: foreground for Share and active tools; omit to read",
            false,
            |s, p| {
                const CMD: &str = "pref.toolForeground";
                if get(p, "color").is_some() {
                    let color = req_string(CMD, p, "color")?;
                    let ink = crate::prefs::parse_tool_foreground(&color).ok_or_else(|| bad(CMD, "give auto or a hex colour such as #123456"))?;
                    if ink != s.prefs.tool_foreground {
                        s.prefs.tool_foreground = ink;
                        s.prefs_unsaved = true;
                    }
                }
                Ok(json!({"color": if s.prefs.tool_foreground.is_empty() { "auto" } else { &s.prefs.tool_foreground }}))
            }
        ),
        spec!("pref.keepTool", "Keep tool selected after use", "{on?}", false, |s, p| pref(s, p, |x| &mut x.keep_tool)),
        spec!(
            "pref.shapeColorFromSelection",
            "New shapes use the selected layer's color",
            "{on?}  rectangles, ellipses, polygons and stars drawn with their tools take the top visible solid fill of the selected layer (over the default properties); without a selection, or one with no solid fill, they keep the default fill (grey, or the one Set default properties set); off by default → {on}",
            false,
            |s, p| pref(s, p, |x| &mut x.shape_color_from_selection)
        ),
        spec!("pref.showNewMasks", "Show new masks by default", "{on?}", false, |s, p| {
            kept_bool_pref(s, p, "pref.showNewMasks", |x| &mut x.show_new_masks)
        }),
        spec!("pref.highlightHover", "Highlight layers on hover", "{on?}", false, |s, p| pref(s, p, |x| &mut x.highlight_on_hover)),
        spec!("pref.importAssetsAsGroups", "Import SVG assets as groups", "{on?}", false, |s, p| {
            kept_bool_pref(s, p, "pref.importAssetsAsGroups", |x| &mut x.import_assets_as_groups)
        }),
        spec!("pref.renameDuplicates", "Rename duplicated layers", "{on?}", false, |s, p| pref(s, p, |x| &mut x.rename_duplicates)),
        spec!("pref.showDimensions", "Show dimensions on objects", "{on?}", false, |s, p| pref(s, p, |x| &mut x.show_dimensions)),
        spec!("pref.numberKeysOpacity", "Use number keys for opacity", "{on?}", false, |s, p| pref(s, p, |x| &mut x.number_keys_opacity)),
        spec!(
            "pref.liveDrag",
            "Redraw layers while dragging",
            "{on?}  on (the default), moved layers are drawn where the pointer takes them; off, only their selection outline follows the pointer and the canvas draws them at their new place when the drag ends, so moving in a heavy file stays smooth (Shift+Cmd/Ctrl+D) → {on}",
            false,
            |s, p| pref(s, p, |x| &mut x.live_drag)
        ),
        spec!(
            "pref.scrollWheelZoom",
            "Scroll wheel zoom",
            "{on?}  a mouse wheel zooms the canvas about the pointer and Cmd/Ctrl+wheel scrolls it (Shift+wheel still scrolls sideways; trackpads are unchanged) → {on}",
            false,
            |s, p| pref(s, p, |x| &mut x.scroll_wheel_zoom)
        ),
        spec!(
            "pref.invertZoom",
            "Invert zoom direction",
            "{on?}  reverses wheel zoom: Cmd/Ctrl+wheel, and a plain mouse wheel with Scroll wheel zoom on, zoom out where they would zoom in (a trackpad pinch and panning are unchanged) → {on}",
            false,
            |s, p| pref(s, p, |x| &mut x.invert_zoom)
        ),
        spec!(
            "pref.wheelStepsFields",
            "Scroll wheel changes number fields",
            "{on?}  the scroll wheel over the number field that has the keyboard steps its value as the arrow keys do (up adds; Shift: the big step); off by default, when the wheel only scrolls the panels → {on}",
            false,
            |s, p| pref(s, p, |x| &mut x.wheel_steps_fields)
        ),
        spec!("pref.reduceMotion", "Reduce motion", "{on?}", false, |s, p| pref(s, p, |x| &mut x.reduce_motion)),
        spec!(
            "pref.uiScale",
            "Interface size",
            "{scale? (a size from 0.75 to 3 relative to the system's display scale: 1 is the system's own size, so 1.25 is 125 %, not 125; outside the range it stops at the nearest end; \"auto\" is 1; omit: just read it)} → {scale}: how large the whole interface is drawn; the canvas zoom is separate",
            false,
            |s, p| {
                match get(p, "scale") {
                    None => {}
                    Some(Value::String(v)) if v.trim().eq_ignore_ascii_case("auto") => s.prefs.ui_scale = 1.0,
                    Some(_) => {
                        let scale = req_num("pref.uiScale", p, "scale")?;
                        s.prefs.ui_scale = crate::clamp_ui_scale(scale).ok_or_else(|| bad("pref.uiScale", "`scale` must be a finite number"))?;
                    }
                }
                Ok(json!({"scale": s.prefs.ui_scale}))
            }
        ),
        spec!(
            "pref.uiScaleUp",
            "Larger interface",
            "{}  the next of the Preferences sizes above the current one; at the largest it stays → {scale}",
            false,
            |s, _| ui_scale_step(s, 1)
        ),
        spec!(
            "pref.uiScaleDown",
            "Smaller interface",
            "{}  the next of the Preferences sizes below the current one; at the smallest it stays → {scale}",
            false,
            |s, _| ui_scale_step(s, -1)
        ),
        spec!("pref.uiScaleReset", "Default interface size", "{}  back to the system's own size (1) → {scale}", false, |s, _| ui_scale_step(s, 0)),
        spec!("pref.autoSave", "Save files automatically", "{on?}", false, |s, p| pref(s, p, |x| &mut x.auto_save)),
        spec!("pref.startOnHome", "Start on the Home screen", "{on?}", false, |s, p| pref(s, p, |x| &mut x.start_on_home)),
        spec!("pref.keepUnsaved", "Keep unsaved files when quitting", "{on?}", false, |s, p| pref(s, p, |x| &mut x.keep_unsaved)),
        spec!(
            "pref.followSpotlight",
            "Follow when someone spotlights",
            "{on?}  on (the default), a spotlight someone starts in a live session takes your view and page along; off, they stay where they are and the spotlight's banner offers to follow → {on}",
            false,
            |s, p| kept_bool_pref(s, p, "pref.followSpotlight", |x| &mut x.follow_spotlight)
        ),
        spec!("pref.nudge", "Nudge amount", "{small?, big?}", false, |s, p| {
            s.prefs.nudge_small = num(p, "small").unwrap_or(s.prefs.nudge_small).clamp(0.01, 1000.0);
            s.prefs.nudge_big = num(p, "big").unwrap_or(s.prefs.nudge_big).clamp(0.01, 10000.0);
            Ok(json!({"small": s.prefs.nudge_small, "big": s.prefs.nudge_big}))
        }),
        spec!(
            "pref.userName",
            "Your name",
            "{name (blank: the default: \"You\" on comments, \"Guest N\" in live sessions)} → {name}: what your comments are signed with and others see you as in live sessions; the live sessions you're in show the new name at once (blank keeps the name they gave you until you join again)",
            false,
            |s, p| {
                let name = req_string("pref.userName", p, "name")?;
                let name: String = name.trim().chars().filter(|c| !c.is_control()).take(crate::live::MAX_NAME).collect();
                let was_default = super::comment::user_name(s) == super::comment::DEFAULT_AUTHOR;
                s.prefs.user_name = if name.is_empty() { super::comment::DEFAULT_AUTHOR.into() } else { name };
                s.prefs.was_default_name |= was_default && s.prefs.user_name != super::comment::DEFAULT_AUTHOR;
                s.live_rename();
                Ok(json!({"name": s.prefs.user_name}))
            }
        ),
        spec!(
            "pref.publishServer",
            "Server for online sharing",
            "{url?: ws://host:port/ or wss://host/path/ (no key; empty: online sharing off; omit: back to the built-in server)} → {url, default (the built-in server)}: where Share ▸ Online keeps files and where join codes are asked",
            false,
            |s, p| {
                const CMD: &str = "pref.publishServer";
                let url = match get(p, "url") {
                    None => crate::live::DEFAULT_SERVER.to_string(),
                    Some(_) => req_string(CMD, p, "url")?.trim().to_string(),
                };
                if !url.is_empty() && !server_address(&url) {
                    return Err(bad(
                        CMD,
                        "the server's address is ws://host:port/ or wss://host/path/, without a key (it is saved with your preferences)",
                    ));
                }
                s.prefs.publish_server = url;
                Ok(json!({"url": s.prefs.publish_server, "default": crate::live::DEFAULT_SERVER}))
            }
        ),
        spec!(
            "pref.agents",
            "Agent settings",
            "{connectAgents?: bool (without the AI-MCP flag: let agents into the open window; off by default), allowAgentControl?: bool (off refuses agents), controlPort?: 0-65535 (0: any free port), readRoot?: folder agents open files from (empty: the agent folder), writeRoot?: folder agents save to (empty: the agent folder), whenAppClosed?: launch|headless|error, allowedServers?: [ws://host:port/ or wss://host/path/ (no query or key; empty: agents reach no server)]} → the agent settings: what agents in the open window may do; only the person changes them, never a request confined to automation roots (an agent's)",
            false,
            pref_agents
        ),
        spec!(
            "pref.language",
            "Interface language",
            "{language: system|en|bs|cs|ru|es|es-419|fr|de|pt-BR|ja|ka|ko|vi|zh-Hans|zh-Hant|…; else English}",
            false,
            |s, p| {
                let lang = req_string("pref.language", p, "language")?;
                let lang = lang.trim();
                // A BCP 47-style tag ("es", "pt-BR", "zh_Hans") or "system".
                let tag = lang.len() <= 35
                    && lang.split(['-', '_']).all(|part| !part.is_empty() && part.len() <= 8 && part.chars().all(|c| c.is_ascii_alphanumeric()));
                if !tag {
                    return Err(bad("pref.language", format!("`{lang}` is not a language code")));
                }
                s.prefs.language = lang.to_string();
                Ok(json!({"language": s.prefs.language}))
            }
        ),
        spec!("app.preferences", "Preferences", "{}", false, |s, _| ui(s, "dialog.preferences")),
        spec!("app.actions", "Actions", "{}", false, |s, _| ui(s, "palette.actions")),
        spec!("help.shortcuts", "Keyboard shortcuts", "{}", false, |s, _| ui(s, "panel.shortcuts")),
        spec!("help.about", "About FigCraft", "{}", false, |s, _| ui(s, "dialog.about")),
        spec!("help.page", "Help page", "{}", false, |s, _| ui(s, "open.help")),
        spec!(
            "help.gettingStarted",
            "Getting started",
            "{show? (default true; false closes them)}  the Getting started tips on the home screen: shows them again (the app opens the home screen), or closes them until asked for → {shown}",
            false,
            |s, p| {
                let show = boolean(p, "show").unwrap_or(true);
                s.prefs.getting_started_dismissed = !show;
                if show {
                    s.request_ui("home.gettingStarted", json!({}));
                }
                Ok(json!({"shown": show}))
            }
        ),
        spec!("libraries.open", "Libraries", "{}", false, |s, _| ui(s, "panel.libraries")),
        spec!(
            "designSystem.open",
            "Design system map",
            "{}  (the Assets panel's view of component.map: which components use which, and those missing documentation)",
            false,
            |s, _| ui(s, "panel.designSystem")
        ),
        spec!(
            "tool.set",
            "Choose tool",
            "{tool: move|scale|hand|frame|section|slice|rectangle|line|arrow|ellipse|polygon|star|pen|pencil|text|document|comment|annotation|shapeBuilder | on boards: sticky|shape|connector|marker|highlighter|eraser|stamp|mindMap|codeBlock}",
            false,
            |s, p| {
                let t = req_string("tool.set", p, "tool")?;
                let t = ToolId::from_id(&t).ok_or_else(|| bad("tool.set", format!("unknown tool `{t}`")))?;
                if t.on_boards() {
                    crate::board::require(s, &format!("tool.{}", t.id()))?;
                }
                if t == ToolId::Annotation {
                    return annotation(s, &json!({}));
                }
                tool(s, t)
            }
        ),
        spec!(
            "tool.crosshair",
            "Move the placement crosshair",
            "{dx?, dy? (arrow-key steps, e.g. 1 or -1), big? (the large nudge, like Shift)} — the arrows with a shape or frame tool chosen and nothing selected: the first shows the crosshair in the middle of the view, the next move it by the nudge amount; Enter (`tool.place`) puts the object there",
            false,
            |s, p| {
                if !s.tool.tool.draws_shape() {
                    return Err(EngineError::Disabled("tool.crosshair".into(), "choose a shape or frame tool first".into()));
                }
                let step = if boolean(p, "big").unwrap_or(false) { s.prefs.nudge_big } else { s.prefs.nudge_small };
                let dir = |k| num(p, k).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-100.0, 100.0) * step;
                let (dx, dy) = (dir("dx"), dir("dy"));
                let (uid, page, centre, half) = {
                    let ds = s.ds()?;
                    let z = ds.view.zoom.max(1e-6);
                    (ds.uid, ds.page, figcraft_geom::Point::new(ds.view.cx, ds.view.cy), (ds.view.vw / z / 2.0, ds.view.vh / z / 2.0))
                };
                // "It will appear in the middle of the viewport": the first arrow shows it there (a
                // crosshair left on another page or document starts over).
                let at = match s.crosshair() {
                    Some(c) => figcraft_geom::Point::new(c.x + dx, c.y + dy),
                    None => centre,
                };
                s.tool.place_at = Some(at);
                s.tool.place_on = Some((uid, page));
                if let Ok(ds) = s.ds_mut() {
                    // "Move the crosshair around the canvas": nudged past an edge of the view, the
                    // view pans by the overshoot to keep it in sight.
                    let v = &mut ds.view;
                    v.cx += (at.x - (v.cx + half.0)).max(0.0) + (at.x - (v.cx - half.0)).min(0.0);
                    v.cy += (at.y - (v.cy + half.1)).max(0.0) + (at.y - (v.cy - half.1)).min(0.0);
                    ds.revision += 1;
                }
                Ok(json!({"x": at.x, "y": at.y}))
            }
        ),
        spec!(
            "tool.place",
            "Place with the tool",
            "{tool? (a shape or frame tool; default the current one), x?, y? (its centre, page coords; default the middle of the view)} — what a click with the tool makes, selected (Enter with the tool chosen)",
            false,
            |s, p| {
                if let Some(t) = string(p, "tool") {
                    let t = ToolId::from_id(&t).ok_or_else(|| bad("tool.place", format!("unknown tool `{t}`")))?;
                    tool(s, t)?;
                }
                let at = num(p, "x").zip(num(p, "y")).map(|(x, y)| figcraft_geom::Point::new(x, y));
                s.place(at)?;
                Ok(json!({"ids": s.selection()}))
            }
        ),
        spec!(
            "tool.pencilBrush",
            "Pencil brush",
            "{preset? (taper|ink|ribbon|bristle|dots|stars|confetti|leaves | null: plain), spacing?, sizeJitter?, rotationJitter?, scatter?, seed?, reversed?} (the brush new Pencil strokes get; omit `preset` to read it)",
            false,
            |s, p| {
                // `null` (unlike a missing preset) clears the brush.
                if let Some(v) = p.get("preset") {
                    let v = if v.is_null() { Value::Null } else { p.clone() };
                    s.tool.pencil_brush = super::props::brush_of(&v).ok_or_else(|| bad("tool.pencilBrush", super::props::BRUSH_HELP))?;
                }
                Ok(json!({"brush": s.tool.pencil_brush}))
            }
        ),
        spec!(
            "tool.scaleAnchor",
            "Scale anchor",
            "{anchor?: tl|t|tr|l|c|r|bl|b|br} (the origin of the Scale tool's factor field: the point of the selection that stays put; defaults to c, handle drags pivot on the opposite handle whatever it is; omit to read it)",
            false,
            |s, p| {
                if let Some(a) = string(p, "anchor") {
                    s.tool.scale_anchor = crate::tools::anchor_of(&a).ok_or_else(|| bad("tool.scaleAnchor", format!("unknown anchor `{a}`")))?;
                    if let Ok(ds) = s.ds_mut() {
                        ds.revision += 1;
                    }
                }
                Ok(json!({"anchor": crate::tools::anchor_name(s.tool.scale_anchor)}))
            }
        ),
        spec!("tool.move", "Move", "{}", false, |s, _| tool(s, ToolId::Move)),
        spec!("tool.scale", "Scale", "{}", false, |s, _| tool(s, ToolId::Scale)),
        spec!("tool.hand", "Hand", "{}", false, |s, _| tool(s, ToolId::Hand)),
        spec!("tool.frame", "Frame", "{}", false, |s, _| tool(s, ToolId::Frame)),
        spec!("tool.section", "Section", "{}", false, |s, _| tool(s, ToolId::Section)),
        spec!("tool.slice", "Slice", "{}", false, |s, _| tool(s, ToolId::Slice)),
        spec!("tool.rectangle", "Rectangle", "{}", false, |s, _| tool(s, ToolId::Rectangle)),
        spec!("tool.line", "Line", "{}", false, |s, _| tool(s, ToolId::Line)),
        spec!("tool.arrow", "Arrow", "{}", false, |s, _| tool(s, ToolId::Arrow)),
        spec!("tool.ellipse", "Ellipse", "{}", false, |s, _| tool(s, ToolId::Ellipse)),
        spec!("tool.polygon", "Polygon", "{}", false, |s, _| tool(s, ToolId::Polygon)),
        spec!("tool.star", "Star", "{}", false, |s, _| tool(s, ToolId::Star)),
        spec!("tool.pen", "Pen", "{}", false, |s, _| tool(s, ToolId::Pen)),
        spec!("tool.pencil", "Pencil", "{}", false, |s, _| tool(s, ToolId::Pencil)),
        spec!("tool.text", "Text", "{}", false, |s, _| tool(s, ToolId::Text)),
        spec!("tool.textOnPath", "Text on a path", "{}  a click on a shape's or vector's path puts new text on it", false, |s, _| {
            tool(s, ToolId::TextOnPath)
        }),
        spec!("tool.document", "Document", "{}  a click places a Markdown document there, its source written in the Design panel", false, |s, _| {
            tool(s, ToolId::Document)
        }),
        spec!("tool.comment", "Comment", "{}", false, |s, _| tool(s, ToolId::Comment)),
        // Shift+T: with a layer selected (or an `id`) the UI is asked for its note at once; in the
        // tool, a press on a layer selects it and asks (the engine never writes the note).
        spec!("tool.annotation", "Annotation", "{id?|ids?}", false, annotation),
        spec!("tool.shapeBuilder", "Shape builder", "{}", false, |s, _| tool(s, ToolId::ShapeBuilder)),
        // `apply: false` is for the UI colour picker: the eyedropper only samples (into
        // `ToolState::picked`) and the picker writes the colour to the paint it edits.
        spec!("edit.pickColor", "Pick color", "{apply?}", false, |s, p| {
            let r = tool(s, ToolId::Eyedropper)?;
            s.tool.pick_only = !boolean(p, "apply").unwrap_or(true);
            s.tool.picked = None;
            Ok(r)
        }),
    ]
}

#[allow(dead_code)]
fn unused(_: NodeId) {}

#[cfg(test)]
mod pref_agents_tests {
    use std::sync::Arc;

    use serde_json::json;

    use crate::Session;
    use crate::file_access::{Roots, confined};

    // The agent settings are the person's: a call confined to automation roots (every agent request
    // in the open window is) reads them but can't change them, so an agent can't widen its folders.
    #[test]
    fn only_an_unconfined_call_changes_the_agent_settings() {
        let mut s = Session::new();
        let agent = Arc::new(Roots::none());
        let wider = json!({"writeRoot": "/anywhere", "controlPort": 7878});
        let refused = confined(Some(&agent), || s.execute("pref.agents", &wider));
        assert!(refused.is_err(), "an agent's call is refused: {refused:?}");
        assert!(s.prefs.agents.write_root.is_empty() && s.prefs.agents.control_port == 0, "nothing changed");
        assert!(confined(Some(&agent), || s.execute("pref.agents", &json!({}))).is_ok(), "reading them is fine");

        assert!(!s.prefs_unsaved, "a refused change leaves nothing to save");
        let set = s.execute("pref.agents", &json!({"writeRoot": "/work", "whenAppClosed": "error"})).unwrap();
        assert!(s.prefs_unsaved, "kept at once, where the CLI reads them");
        assert_eq!(set["writeRoot"], "/work");
        assert_eq!(s.prefs.agents.when_app_closed, crate::WhenAppClosed::Error);
        assert!(s.execute("pref.agents", &json!({"whenAppClosed": "sometimes"})).is_err());
        assert!(s.execute("pref.agents", &json!({"controlPort": 70000})).is_err());
        assert!(s.execute("pref.agents", &json!({"allowAgentControl": "no"})).is_err(), "Allow Agent Control is true or false");
        assert!(s.execute("pref.agents", &json!({"connectAgents": "yes"})).is_err(), "connectAgents is true or false");
        assert!(s.execute("pref.agents", &json!({"connect": true})).is_err(), "not one of the settings it takes");
        assert_eq!(s.prefs.agents.write_root, "/work", "a refused change leaves the settings as they were");
    }

    // Without the AI-MCP flag the person lets agents into the open window (`connectAgents`), off by
    // default: a saved Control Port is never consent, and a port edit doesn't turn it on. Only the
    // person changes it, never an agent.
    #[test]
    fn only_the_persons_saved_choice_lets_agents_in() {
        let consent = |text: &str| {
            let p: crate::Prefs = serde_json::from_str(text).unwrap();
            crate::agents_consent(p.connect_agents)
        };
        assert!(!consent("{}"), "off by default");
        assert!(!consent(r#"{"agents":{"controlPort":7878}}"#), "a saved port is no consent");
        assert!(!consent(r#"{"agents":{"controlPort":7878},"connectAgents":false}"#), "a saved refusal");
        assert!(consent(r#"{"connectAgents":true}"#));
        assert!(!consent(r#"{"connectAgents":"yes"}"#), "not a choice");

        let mut s = Session::new();
        let port = s.execute("pref.agents", &json!({"controlPort": 7979})).unwrap();
        assert_eq!(port["connectAgents"], false, "a port edit is no consent");
        assert_eq!(s.prefs.connect_agents_at, None);
        s.execute("pref.agents", &json!({"controlPort": 0})).unwrap();
        let agent = Arc::new(Roots::none());
        assert!(confined(Some(&agent), || s.execute("pref.agents", &json!({"connectAgents": true}))).is_err(), "an agent can't let itself in");
        let control = crate::file_access::from_automation(|| s.execute("pref.agents", &json!({"connectAgents": true, "controlPort": 7979})));
        assert!(control.is_err(), "nor a control-channel request without roots");
        assert_eq!(s.prefs.agents.control_port, 0);
        assert_eq!(s.prefs.connect_agents, None);
        let set = s.execute("pref.agents", &json!({"connectAgents": true})).unwrap();
        assert_eq!(set["connectAgents"], true);
        assert!(s.prefs.connect_agents_at.is_some(), "this run's choice, which the save keeps while it is the newest");
        let saved = serde_json::to_value(&s.prefs).unwrap();
        assert_eq!(saved["connectAgents"], true, "saved under PhotoCraft's key");
        // In a window started with automation roots the person's own input is confined too, and
        // still theirs; a control request inside it is not.
        let mine = confined(Some(&agent), || crate::file_access::by_person(|| s.execute("pref.agents", &json!({"connectAgents": false}))));
        assert!(mine.is_ok(), "the person takes it back in a window with roots");
        let sent = confined(Some(&agent), || {
            crate::file_access::by_person(|| crate::file_access::from_automation(|| s.execute("pref.agents", &json!({"connectAgents": true}))))
        });
        assert!(sent.is_err(), "a control request in that window can't let agents in");
        assert_eq!(s.prefs.connect_agents, Some(false));
    }

    // The servers agents may reach are the person's too, and never carry a key.
    #[test]
    fn only_the_person_allows_servers_and_never_with_a_key() {
        let mut s = Session::new();
        let agent = Arc::new(Roots::none());
        let servers = json!({"allowedServers": ["wss://figcraft.example.com/"]});
        assert!(confined(Some(&agent), || s.execute("pref.agents", &servers)).is_err(), "an agent can't allow a server");
        assert!(s.prefs.agent_servers.is_empty());

        let set = s.execute("pref.agents", &servers).unwrap();
        assert_eq!(set["allowedServers"], json!(["wss://figcraft.example.com/"]));
        for bad in [
            json!(["wss://figcraft.example.com/?key=secret"]),
            json!(["https://figcraft.example.com/"]),
            json!("wss://a/"),
            json!([5]),
            json!(["wss://"]),
            json!(["wss://figcraft.example.com:0/"]),
            json!(["wss://figcraft.example.com/team/../shared/"]),
            json!(["ws://bad_host/"]),
        ] {
            assert!(s.execute("pref.agents", &json!({"allowedServers": bad})).is_err(), "{bad} is refused");
        }
        assert_eq!(s.prefs.agent_servers, ["wss://figcraft.example.com/"], "a refused list leaves the one before");
        assert!(s.execute("pref.agents", &json!({"allowedServers": ["WSS://figcraft.example.com/"]})).is_ok(), "the scheme in any case");
        assert!(
            s.execute("pref.agents", &json!({"allowedServers": ["wss://figcraft.example.com/team/v1.2/"]})).is_ok(),
            "a dot inside a part is fine"
        );
        assert!(s.execute("pref.agents", &json!({"allowedServers": []})).unwrap()["allowedServers"].as_array().unwrap().is_empty());
    }

    // A hand-edited agents entry that doesn't read costs only itself, not the other preferences.
    #[test]
    fn a_bad_agents_entry_reads_as_the_defaults() {
        let prefs: crate::Prefs = serde_json::from_value(json!({"theme": "dark", "agents": 5})).unwrap();
        assert_eq!((prefs.theme.as_str(), prefs.agents), ("dark", crate::AgentSettings::default()));
        let prefs: crate::Prefs = serde_json::from_value(json!({"agents": {"whenAppClosed": "headless"}})).unwrap();
        assert_eq!(prefs.agents.when_app_closed, crate::WhenAppClosed::Headless);
    }
}

#[cfg(test)]
mod start_on_home_tests {
    use serde_json::json;

    use crate::Session;

    #[test]
    fn start_on_home_is_a_preference_that_persists() {
        let mut s = Session::new();
        assert!(!s.prefs.start_on_home);
        assert_eq!(s.execute("pref.startOnHome", &json!({})).unwrap()["on"], true);
        assert!(s.prefs.start_on_home);
        // Saved with the other preferences and read back; older settings files without it read as off.
        let saved: crate::Prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
        assert!(saved.start_on_home);
        assert_eq!(s.execute("pref.startOnHome", &json!({"on": false})).unwrap()["on"], false);
        let old: crate::Prefs = serde_json::from_value(json!({"theme": "dark"})).unwrap();
        assert!(!old.start_on_home);
    }

    #[test]
    fn tool_foreground_defaults_to_automatic_and_persists_valid_hex() {
        let mut s = Session::new();
        let cmd = "pref.toolForeground";
        assert_eq!(s.execute(cmd, &json!({})).unwrap()["color"], "auto");
        assert_eq!(s.execute(cmd, &json!({"color": "abc"})).unwrap()["color"], "#AABBCC");
        assert!(s.prefs_unsaved);
        s.prefs_unsaved = false;
        for invalid in [json!("invalid"), json!("#12345678"), json!(false)] {
            assert!(s.execute(cmd, &json!({"color": invalid})).is_err());
        }
        assert!(!s.prefs_unsaved);
        let saved = serde_json::to_value(&s.prefs).unwrap();
        assert_eq!(serde_json::from_value::<crate::Prefs>(saved).unwrap().tool_foreground, "#AABBCC");
        assert_eq!(s.execute(cmd, &json!({"color": "auto"})).unwrap()["color"], "auto");
        let old: crate::Prefs = serde_json::from_value(json!({"theme": "dark", "tool_foreground": 42})).unwrap();
        assert!(old.tool_foreground.is_empty());
        assert_eq!(old.theme, "dark");
    }

    #[test]
    fn the_accent_colour_takes_presets_and_hex_and_persists() {
        let mut s = Session::new();
        let read = s.execute("pref.accentColor", &json!({})).unwrap();
        assert_eq!((read["color"].as_str(), read["preset"].as_str()), (Some(crate::DEFAULT_ACCENT), Some("green")), "the built-in green");
        assert!(!s.prefs_unsaved, "reading it leaves nothing to save");
        assert_eq!(s.execute("pref.accentColor", &json!({"color": "Blue"})).unwrap()["preset"], "blue");
        assert!(s.prefs_unsaved, "a change is kept at once");
        let blue = s.prefs.accent.clone();
        assert!(!blue.is_empty());
        // Saved next to the theme and read back.
        let saved = serde_json::to_value(&s.prefs).unwrap();
        assert_eq!(saved["accent"], blue.as_str());
        let back: crate::Prefs = serde_json::from_value(saved).unwrap();
        assert_eq!(back.accent, blue);
        // A hex colour, short or long, with or without `#`, in any case.
        let set = s.execute("pref.accentColor", &json!({"color": "f80"})).unwrap();
        assert_eq!((set["color"].as_str(), set["preset"].as_str()), (Some("#FF8800"), None));
        assert_eq!(s.execute("pref.accentColor", &json!({"color": "#0d99ff"})).unwrap()["color"], blue.as_str(), "the blue preset's own value");
        // Not a colour: refused, and the accent stays.
        s.prefs_unsaved = false;
        for junk in [json!("#12345"), json!("teal"), json!("#GGGGGG"), json!(""), json!(5), json!("#0D99FF; x")] {
            assert!(s.execute("pref.accentColor", &json!({"color": junk})).is_err(), "{junk} is refused");
        }
        assert!(s.prefs.accent == blue && !s.prefs_unsaved, "a refused colour leaves nothing to save");
        // Back to the built-in green: nothing is saved for it, and older settings files read as it.
        s.execute("pref.accentColor", &json!({"color": "default"})).unwrap();
        assert!(s.prefs_unsaved, "the reset is kept at once too");
        assert!(s.prefs.accent.is_empty() && serde_json::to_value(&s.prefs).unwrap().get("accent").is_none());
        for (saved, want) in [(json!("#0D99FF"), "#0D99FF"), (json!("nonsense"), ""), (json!(7), ""), (json!(null), "")] {
            let p: crate::Prefs = serde_json::from_value(json!({"theme": "dark", "accent": saved})).unwrap();
            assert_eq!((p.theme.as_str(), p.accent.as_str()), ("dark", want), "a hand-edited accent costs only itself");
        }
    }

    #[test]
    fn keep_unsaved_is_a_checked_preference_that_persists() {
        let mut s = Session::new();
        assert_eq!(super::checked(&s, "pref.keepUnsaved"), Some(false), "off by default, shown unchecked");
        assert_eq!(s.execute("pref.keepUnsaved", &json!({})).unwrap()["on"], true);
        assert_eq!(super::checked(&s, "pref.keepUnsaved"), Some(true), "the menus show it checked");
        // Saved with the other preferences and read back; older settings files without it read as off.
        let saved: crate::Prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
        assert!(saved.keep_unsaved);
        assert_eq!(s.execute("pref.keepUnsaved", &json!({"on": false})).unwrap()["on"], false);
        assert_eq!(super::checked(&s, "pref.keepUnsaved"), Some(false));
        let old: crate::Prefs = serde_json::from_value(json!({"theme": "dark"})).unwrap();
        assert!(!old.keep_unsaved);
    }

    #[test]
    fn follow_spotlight_refuses_a_bad_value_and_asks_to_be_kept() {
        let mut s = Session::new();
        assert!(s.prefs.follow_spotlight, "on by default");
        for bad in [json!({"on": {}}), json!({"on": "maybe"}), json!({"on": [true]}), json!({"on": null})] {
            assert!(s.execute("pref.followSpotlight", &bad).is_err(), "{bad}");
            assert!(s.prefs.follow_spotlight && !s.prefs_unsaved, "{bad} changed nothing");
        }
        assert_eq!(s.execute("pref.followSpotlight", &json!({})).unwrap()["on"], false);
        assert!(s.prefs_unsaved, "a change is kept at once");
    }

    #[test]
    fn the_arrows_pan_64_px_and_320_with_shift_as_measured_in_figma() {
        let mut s = crate::Session::new();
        s.execute("view.set", &json!({"zoom": 1.0, "cx": 300, "cy": 200})).unwrap();
        s.execute("view.pan", &json!({"dx": 1})).unwrap();
        let v = &s.ds().unwrap().view;
        assert_eq!((v.cx, v.cy), (364.0, 200.0), "one press pans 64 px");
        s.execute("view.pan", &json!({"dy": -1, "big": true})).unwrap();
        let v = &s.ds().unwrap().view;
        assert_eq!((v.cx, v.cy), (364.0, -120.0), "Shift pans 320 px");
    }

    #[test]
    fn the_arrow_pan_is_the_same_screen_distance_at_any_zoom_on_both_axes() {
        // (zoom, dx, dy, big, expected centre change in document px)
        let cases = [
            (2.0, 1.0, 0.0, false, 32.0, 0.0),
            (0.5, 1.0, 0.0, false, 128.0, 0.0),
            (2.0, 0.0, 1.0, true, 0.0, 160.0),
            (0.5, 0.0, 1.0, true, 0.0, 640.0),
            (1.0, -1.0, 0.0, false, -64.0, 0.0),
            (1.0, 1.0, 0.0, true, 320.0, 0.0),
            (1.0, -1.0, 0.0, true, -320.0, 0.0),
            (1.0, 0.0, -1.0, false, 0.0, -64.0),
            (1.0, 0.0, 1.0, false, 0.0, 64.0),
            (1.0, 0.0, -1.0, true, 0.0, -320.0),
        ];
        for (zoom, dx, dy, big, ex, ey) in cases {
            let mut s = crate::Session::new();
            s.execute("view.set", &json!({"zoom": zoom, "cx": 300, "cy": 200})).unwrap();
            s.execute("view.pan", &json!({"dx": dx, "dy": dy, "big": big})).unwrap();
            let v = &s.ds().unwrap().view;
            let got = (v.cx - 300.0, v.cy - 200.0);
            assert!(
                (got.0 - ex).abs() < 1e-6 && (got.1 - ey).abs() < 1e-6,
                "zoom {zoom} dx {dx} dy {dy} big {big}: moved {got:?}, expected {:?}",
                (ex, ey)
            );
        }
    }
}
