//! An in-process engine session that answers the control-channel methods itself, so agents can
//! design, render and export without a window.

use base64::Engine as _;
use figcraft_doc::{ExportFormat, NodeId};
use figcraft_engine::{PointerEvent, PointerKind, Session, textedit};
use serde_json::{Value, json};

use crate::backend::Backend;

/// Headless backend: a [`Session`] with one untitled document.
pub struct Headless {
    pub session: Session,
    /// Where the settings a headless session keeps between runs live ([`Headless::with_prefs_file`]).
    prefs_file: Option<std::path::PathBuf>,
    /// Enhanced contrast as the file holds it as far as this session knows: only a change made in
    /// this session is written, so a session started earlier never puts back its stale value.
    kept_contrast: bool,
    /// Whether a command set Enhanced contrast during the current call (directly or as a batch
    /// step that succeeded): that value is kept even when this session already had it.
    contrast_set: bool,
}

/// The file in the app's settings folder that keeps a headless session's settings between runs
/// ([`Headless::with_prefs_file`]); the window's own preferences file is the app's alone.
pub const HEADLESS_PREFS_FILE: &str = "headless-prefs.json";

/// Enhanced contrast as the headless settings file `path` keeps it ([`HEADLESS_PREFS_FILE`]);
/// `None` when the file is missing, unreadable or doesn't say.
pub fn kept_contrast(path: &std::path::Path) -> Option<bool> {
    let kept = std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok())?;
    kept.get("enhanced_contrast").and_then(Value::as_bool)
}

/// Keep Enhanced contrast `on` in the headless settings file `path`, through a temporary file of
/// its own, so sessions saving at the same moment don't mix their writes. `Err` says why it
/// couldn't be kept.
pub fn keep_contrast(path: &std::path::Path, on: bool) -> Result<(), String> {
    let text = json!({"enhanced_contrast": on}).to_string();
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("json.{}.{n}.tmp", std::process::id()));
    let written =
        path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&tmp, text)).and_then(|()| std::fs::rename(&tmp, path));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        let why = format!("couldn't keep Enhanced contrast in {}: {e}; it applies to this session only", path.display());
        log::warn!("{why}");
        why
    })
}

impl Default for Headless {
    fn default() -> Self {
        Self::new()
    }
}

/// Largest side of a headless page render (pixels), so screenshots stay a sensible size.
const MAX_SIDE: f64 = 4096.0;

fn b(p: &Value, k: &str) -> bool {
    figcraft_engine::params::boolean(p, k).unwrap_or(false)
}

/// Pen pressure `k` (0..1), if given.
fn pressure(p: &Value, k: &str) -> Option<f32> {
    f(p, k).filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0) as f32)
}

fn f(p: &Value, k: &str) -> Option<f64> {
    figcraft_engine::params::num(p, k)
}

fn ids_of(p: &Value) -> Vec<NodeId> {
    p.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(figcraft_engine::params::id_of).collect()).unwrap_or_default()
}

impl Headless {
    /// A session with one new, empty document.
    pub fn new() -> Self {
        Self::with_session(Session::new())
    }

    /// Wrap an existing session (it can host and join live sessions: an agent takes part with
    /// its own cursor, `collab.cursor`).
    pub fn with_session(mut session: Session) -> Self {
        if !session.live.available() {
            session.live.install(Box::new(figcraft_collab_net::NetLink::new(std::sync::Arc::new(|| {}))));
        }
        Self { session, prefs_file: None, kept_contrast: false, contrast_set: false }
    }

    /// Keep the settings a headless session can change and keep (Enhanced contrast,
    /// `pref.enhancedContrast`) in `path`: read now, so a new session starts with what the last one
    /// kept, and written when a command in this session changed them. A missing or unreadable file
    /// leaves the defaults.
    pub fn with_prefs_file(mut self, path: std::path::PathBuf) -> Self {
        if let Some(on) = kept_contrast(&path) {
            self.session.prefs.enhanced_contrast = on;
        }
        self.kept_contrast = self.session.prefs.enhanced_contrast;
        self.prefs_file = Some(path);
        self
    }

    /// Write the kept settings when the call set them (`pref.enhancedContrast` succeeded, also as a
    /// batch step, so an explicit value is kept even when this session already had it) or changed
    /// them. Other commands that keep preferences at once (`prefs_unsaved`), and a contrast step
    /// that failed, leave the file alone, so a session opened earlier never puts back its stale
    /// value. Each write goes through a temporary file of its own, so sessions saving at the same
    /// moment don't mix their writes. `Err` says why the value couldn't be kept.
    fn keep_prefs(&mut self) -> Result<(), String> {
        self.session.prefs_unsaved = false;
        let set = std::mem::take(&mut self.contrast_set);
        let on = self.session.prefs.enhanced_contrast;
        if !set && on == self.kept_contrast {
            return Ok(());
        }
        let Some(path) = &self.prefs_file else { return Ok(()) };
        let kept = keep_contrast(path, on);
        // Said once, with the call that set it: later calls don't try (and fail) again.
        self.kept_contrast = on;
        kept
    }

    fn execute(&mut self, cmd: &str, params: &Value) -> Result<Value, String> {
        self.execute_as(None, cmd, params)
    }

    /// A command for `agent` (an AI agent's name, `engine.execute {agent}`) or for the user.
    fn execute_as(&mut self, agent: Option<&str>, cmd: &str, params: &Value) -> Result<Value, String> {
        // What happened in a live session since the last call (latest presence only).
        // No frames to spread a burst over: take all of it before the command.
        while self.session.live_poll() && self.session.live_backlog() {}
        let r = self.session.execute_as(agent, cmd, params).map_err(|e| e.to_string());
        self.session.live_sync();
        // No UI: dialogs and panels requested by commands are dropped; a preference a command set
        // is noted, to be kept.
        self.contrast_set |= self.session.ui_requests.iter().any(|u| u.kind == figcraft_engine::cmd::view::CONTRAST_SET);
        self.session.ui_requests.clear();
        r
    }

    fn pointer(&mut self, p: &Value) -> Result<Value, String> {
        let zoom = self.session.ds().map(|d| d.view.zoom).unwrap_or(1.0).max(1e-6);
        let (x, y) = match (f(p, "x"), f(p, "y")) {
            (Some(x), Some(y)) => (x, y),
            _ => match (f(p, "sx"), f(p, "sy"), self.session.ds()) {
                (Some(sx), Some(sy), Ok(ds)) => ds.view.screen_to_page(sx, sy),
                _ => return Err("pass x, y (page coordinates) or sx, sy (screen)".into()),
            },
        };
        let mk = |kind: PointerKind, x: f64, y: f64| PointerEvent {
            kind,
            x,
            y,
            sx: x * zoom,
            sy: y * zoom,
            shift: b(p, "shift"),
            alt: b(p, "alt"),
            cmd: b(p, "cmd"),
            ctrl: b(p, "ctrl"),
            space: b(p, "space"),
            zoom,
            pressure: pressure(p, "pressure"),
        };
        // A drag's pressure goes from `pressure` to `pressureTo`.
        let (pr0, pr1) = (pressure(p, "pressure"), pressure(p, "pressureTo").or(pressure(p, "pressure")));
        let kind = p.get("kind").and_then(Value::as_str).unwrap_or("click");
        let mut events = Vec::new();
        match kind {
            "down" => events.push(mk(PointerKind::Down, x, y)),
            "move" => events.push(mk(PointerKind::Move, x, y)),
            "up" => events.push(mk(PointerKind::Up, x, y)),
            "hover" => events.push(mk(PointerKind::Hover, x, y)),
            "double" | "doubleclick" | "dblclick" => events.push(mk(PointerKind::DoubleClick, x, y)),
            "click" => {
                events.push(mk(PointerKind::Down, x, y));
                events.push(mk(PointerKind::Up, x, y));
            }
            "drag" => {
                let to = p.get("to").and_then(Value::as_array).ok_or("drag needs `to: [x, y]`")?;
                let tx = to.first().and_then(figcraft_engine::params::f64_of).ok_or("bad `to`: expected [x, y]")?;
                let ty = to.get(1).and_then(figcraft_engine::params::f64_of).ok_or("bad `to`: expected [x, y]")?;
                let steps = p.get("steps").and_then(Value::as_u64).unwrap_or(8).clamp(1, 200);
                events.push(mk(PointerKind::Down, x, y));
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    let pressure = pr0.zip(pr1).map(|(a, b)| a + (b - a) * t as f32);
                    events.push(PointerEvent { pressure, ..mk(PointerKind::Move, x + (tx - x) * t, y + (ty - y) * t) });
                }
                events.push(PointerEvent { pressure: pr1, ..mk(PointerKind::Up, tx, ty) });
            }
            other => return Err(format!("unknown pointer kind `{other}` (down|move|up|click|double|hover|drag)")),
        }
        for ev in &events {
            let r = figcraft_engine::guard::run("ui.pointer", || self.session.pointer(ev));
            self.session.ui_requests.clear();
            r.map_err(|e| e.to_string())?;
        }
        Ok(
            json!({"selection": self.session.selection(), "tool": self.session.tool.tool.id(), "textEdit": self.session.ds().ok().and_then(|d| d.text_edit.clone())}),
        )
    }

    fn key(&mut self, p: &Value) -> Result<Value, String> {
        use figcraft_engine::keymap::{Context, Mods, Platform, lookup, normalize};
        let key = p.get("key").and_then(Value::as_str).ok_or("`key` required")?;
        let m = Mods { shift: b(p, "shift"), alt: b(p, "alt"), cmd: b(p, "cmd"), ctrl: b(p, "ctrl") };
        let platform = Platform::current();
        // Text editing keys go to the editor, after the shortcuts live while editing; other
        // Cmd+letter shortcuts (undo…) still reach the canvas.
        if self.session.ds().map(|d| d.text_edit.is_some()).unwrap_or(false) {
            if let Some(bd) = lookup(platform, Context::Text, key, m).filter(|_| m.cmd || m.alt || m.ctrl) {
                self.execute(bd.id, &json!({}))?;
                return Ok(json!({"command": bd.id}));
            }
            if !(m.cmd && key.len() == 1) {
                let (word, line) = figcraft_engine::keymap::text_motion(platform, key, m);
                textedit::key(&mut self.session, key, m.shift, word, line).map_err(|e| e.to_string())?;
                return Ok(json!({"ok": true, "textEdit": true}));
            }
        }
        // Vector edit mode and shape builder keys (tools, nudging points, delete, join, Enter), as
        // on the canvas.
        if self.session.tool_key(key, m.shift, m.alt, m.cmd).map_err(|e| e.to_string())? {
            return Ok(json!({"ok": true}));
        }
        if let Some(bd) = lookup(platform, Context::Canvas, key, m) {
            match bd.id {
                "select.none" => self.session.escape().map_err(|e| e.to_string())?,
                // Enter with a shape or frame tool chosen places one in the middle of the view.
                "select.children" if self.session.tool.tool.draws_shape() => {
                    self.execute("tool.place", &json!({}))?;
                }
                // Enter on a text layer starts editing it.
                "select.children" if self.single_text().is_some() => {
                    self.execute("text.edit.begin", &json!({"id": self.single_text()}))?;
                }
                // Enter on shapes edits them as vectors (several at once).
                "select.children" if self.vector_targets().is_some() => {
                    self.execute("vector.edit.begin", &json!({"ids": self.vector_targets()}))?;
                }
                id => {
                    self.execute(id, &json!({}))?;
                }
            }
            return Ok(json!({"command": bd.id, "tool": self.session.tool.tool.id()}));
        }
        let (name, _) = normalize(key).ok_or_else(|| format!("unknown key `{key}`"))?;
        match name {
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" => {
                let (dx, dy) = match name {
                    "ArrowLeft" => (-1, 0),
                    "ArrowRight" => (1, 0),
                    "ArrowUp" => (0, -1),
                    _ => (0, 1),
                };
                // With nothing selected the arrows pan the view.
                let cmd = if self.session.selection().is_empty() { "view.pan" } else { "transform.nudge" };
                self.execute(cmd, &json!({"dx": dx, "dy": dy, "big": m.shift}))
            }
            // Number keys set the selection's opacity.
            d if m.is_none() && d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) && self.session.prefs.number_keys_opacity => {
                self.execute("object.opacityKeys", &json!({"digits": d}))
            }
            _ => Err(format!("no shortcut for `{key}` with these modifiers")),
        }
    }

    /// The selected layer when exactly one text layer is selected.
    /// The selected layers Enter edits as vectors (see `vectoredit::enter_targets`).
    fn vector_targets(&self) -> Option<Vec<NodeId>> {
        figcraft_engine::vectoredit::enter_targets(self.session.doc().ok()?, &self.session.selection())
    }

    fn single_text(&self) -> Option<NodeId> {
        let sel = self.session.selection();
        let doc = self.session.doc().ok()?;
        match sel.as_slice() {
            [id] if doc.node(*id).is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_))) => Some(*id),
            _ => None,
        }
    }

    fn render_to(&mut self, p: &Value) -> Result<Value, String> {
        let scale = f(p, "scale").unwrap_or(1.0);
        let ids: Vec<u64> = ids_of(p).into_iter().map(|i| i.0).collect();
        let bytes = self.render_png(&ids, scale)?;
        let (w, h) = crate::png_size(&bytes).unwrap_or((0, 0));
        match p.get("path").and_then(Value::as_str) {
            Some(path) => {
                figcraft_engine::file_access::write(path, &bytes).map_err(|e| e.to_string())?;
                Ok(json!({"path": path, "width": w, "height": h, "bytes": bytes.len()}))
            }
            None => Ok(json!({"format": "png", "width": w, "height": h, "data": base64::engine::general_purpose::STANDARD.encode(&bytes)})),
        }
    }

    fn inspect_ui(&self) -> Value {
        let view = self.session.ds().ok().map(|d| serde_json::to_value(&d.view).unwrap_or(Value::Null));
        json!({
            "backend": "headless",
            "status": self.session.status(),
            "tool": self.session.tool_info(),
            "view": view,
            "message": self.session.message,
        })
    }
}

impl Headless {
    fn dispatch(&mut self, method: &str, p: Value) -> Result<Value, String> {
        match method {
            "engine.execute" => {
                let cmd = p.get("command").and_then(Value::as_str).ok_or("`command` required")?.to_string();
                let params = match p.get("params") {
                    None | Some(Value::Null) => json!({}),
                    Some(v) => v.clone(),
                };
                self.execute_as(p.get("agent").and_then(Value::as_str), &cmd, &params)
            }
            "engine.commands" => Ok(Value::Array(
                figcraft_engine::all_commands().iter().map(|c| json!({"id": c.id, "label": c.label, "params": c.params, "menu": c.menu(), "shortcut": c.shortcut(), "undoable": c.history})).collect(),
            )),
            "document.inspect" => {
                let depth = p.get("depth").and_then(Value::as_u64).unwrap_or(8).min(64) as usize;
                let options = figcraft_engine::inspect::InspectOptions::parse(&p)?;
                Ok(figcraft_engine::inspect::document_with_options(&self.session, depth, b(&p, "allPages"), &options))
            }
            "node.get" => {
                let id = p.get("id").and_then(figcraft_engine::params::id_of).ok_or("`id` required (a node id)")?;
                let depth = p.get("depth").and_then(Value::as_u64).unwrap_or(1).min(64) as usize;
                let doc = self.session.doc().map_err(|e| e.to_string())?;
                if !doc.contains(id) {
                    return Err(format!("no such node {id}"));
                }
                let options = figcraft_engine::inspect::InspectOptions::parse(&p)?;
                Ok(figcraft_engine::inspect::node_json_with_options(doc, id, depth, &options))
            }
            "ui.inspect" => Ok(self.inspect_ui()),
            "ui.pointer" => self.pointer(&p),
            "ui.key" => self.key(&p),
            "ui.type" => {
                let text = p.get("text").and_then(Value::as_str).ok_or("`text` required")?;
                if !self.session.ds().map(|d| d.text_edit.is_some()).unwrap_or(false) {
                    return Err("not editing text: double-click a text layer, press Enter on it, or run text.edit.begin {id}".into());
                }
                textedit::insert(&mut self.session, text).map_err(|e| e.to_string())?;
                Ok(json!({"ok": true}))
            }
            "ui.render" => self.render_to(&p),
            "ui.screenshot" => {
                let bytes = self.screenshot_png()?;
                let (w, h) = crate::png_size(&bytes).unwrap_or((0, 0));
                match p.get("path").and_then(Value::as_str) {
                    Some(path) => {
                        figcraft_engine::file_access::write(path, &bytes).map_err(|e| e.to_string())?;
                        Ok(json!({"path": path, "width": w, "height": h}))
                    }
                    None => Ok(json!({"format": "png", "width": w, "height": h, "data": base64::engine::general_purpose::STANDARD.encode(&bytes)})),
                }
            }
            "events.poll" => {
                let after = p.get("after").and_then(Value::as_u64).unwrap_or(0);
                let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(100).clamp(1, 1000) as usize;
                let topics = figcraft_engine::events::topics(p.get("topics"))?;
                // Headless has no other writer to wait for.
                let result = self.session.events.poll(after, &topics, limit, std::time::Duration::ZERO);
                serde_json::to_value(result).map_err(|e| e.to_string())
            }
            "app.quit" => Ok(json!({"ok": true})),
            other => Err(format!("unknown method `{other}`")),
        }
    }
}

impl Backend for Headless {
    /// With `document` (an `id` from `doc.list`, or an open file's path) the call acts on that
    /// file, and the file in front stays in front.
    fn call(&mut self, method: &str, p: Value) -> Result<Value, String> {
        let r = match p.get("document").filter(|d| !d.is_null()) {
            None => self.dispatch(method, p),
            Some(target) => {
                let forward = self.session.bring_forward(target).map_err(|e| e.to_string())?;
                let r = self.dispatch(method, p);
                self.session.put_back(forward);
                r
            }
        };
        // A change the session made but couldn't keep says so in the result, so a caller can tell a
        // session-only change from a kept preference.
        match (self.keep_prefs(), r) {
            (Err(why), Ok(Value::Object(mut o))) => {
                o.insert("notKept".into(), Value::String(why));
                Ok(Value::Object(o))
            }
            (Err(why), Ok(other)) => Ok(json!({"result": other, "notKept": why})),
            (_, r) => r,
        }
    }

    fn has_ui(&self) -> bool {
        false
    }

    fn describe(&self) -> String {
        "headless (in-process engine session; no window)".into()
    }

    fn agent_folders(&mut self) -> Result<Value, String> {
        Ok(figcraft_engine::file_access::folders_answer(figcraft_engine::file_access::current().as_deref()))
    }

    fn render_png(&mut self, ids: &[u64], scale: f64) -> Result<Vec<u8>, String> {
        let scale = if scale.is_finite() && scale > 0.0 { scale.min(64.0) } else { 1.0 };
        let page = self.session.page().map_err(|e| e.to_string())?;
        let doc = self.session.doc().map_err(|e| e.to_string())?;
        if !ids.is_empty() {
            let ids: Vec<NodeId> = ids.iter().map(|i| NodeId(*i)).collect();
            for i in &ids {
                if !doc.contains(*i) {
                    return Err(format!("no such node {i}"));
                }
            }
            return figcraft_engine::cmd::file::design_bytes(doc, &ids, ExportFormat::Png, scale).map_err(|e| e.to_string());
        }
        let bounds = doc.page_content_bounds(page).ok_or("the current page is empty: nothing to render")?;
        let side = bounds.width().max(bounds.height()).max(1.0);
        let scale = scale.min(MAX_SIDE / side);
        let view = figcraft_render::View {
            origin: (bounds.x0, bounds.y0),
            scale,
            width: (bounds.width() * scale).ceil().max(1.0) as u32,
            height: (bounds.height() * scale).ceil().max(1.0) as u32,
        };
        let pix = figcraft_render::render_view(doc, page, &view, &Default::default()).ok_or("render failed")?;
        figcraft_render::encode_png(&pix)
    }

    fn screenshot_png(&mut self) -> Result<Vec<u8>, String> {
        // No window: the page with a margin, zoomed to fit 1600 px.
        let page = self.session.page().map_err(|e| e.to_string())?;
        let doc = self.session.doc().map_err(|e| e.to_string())?;
        let b = doc.page_content_bounds(page).unwrap_or(figcraft_geom::Rect::new(0.0, 0.0, 800.0, 600.0));
        let b = b.inflate(32.0, 32.0);
        let scale = (1600.0 / b.width().max(b.height()).max(1.0)).min(2.0);
        let view = figcraft_render::View {
            origin: (b.x0, b.y0),
            scale,
            width: (b.width() * scale).ceil().max(1.0) as u32,
            height: (b.height() * scale).ceil().max(1.0) as u32,
        };
        let pix = figcraft_render::render_view(doc, page, &view, &Default::default()).ok_or("render failed")?;
        figcraft_render::encode_png(&pix)
    }
}

#[cfg(test)]
mod document_tests {
    use super::{Backend, Headless};
    use serde_json::json;

    #[test]
    fn explicit_switch_survives_document_routing_but_edits_and_errors_do_not_switch() {
        // Headless routing preserves the same file-selection behavior as an attached app.
        let mut backend = Headless::default();
        let back = backend.session.docs[0].uid;
        backend.call("engine.execute", json!({"command": "file.new", "params": {}})).unwrap();
        backend.call("engine.execute", json!({"command": "frame.create", "document": back, "params": {"width": 200, "height": 200}})).unwrap();
        assert_eq!(backend.session.active, 1);
        assert!(backend.call("engine.execute", json!({"command": "doc.switch", "document": back, "params": {"index": 999}})).is_err());
        assert_eq!(backend.session.active, 1);
        backend.call("engine.execute", json!({"command": "doc.switch", "document": back, "params": {"index": 0}})).unwrap();
        assert_eq!(backend.session.active, 0);
    }

    #[test]
    fn nested_batches_track_only_successful_document_switches() {
        // Nested commands use the same selection tracking as a direct call.
        let switch = json!({"command": "doc.switch", "params": {"index": 0}});
        let failed = json!({"command": "command.batch", "params": {"commands": [switch, {"command": "does.not.exist"}]}});
        for (params, expected) in [
            (json!({"commands": [switch]}), 0usize),
            (json!({"commands": [{"command": "command.batch", "params": {"commands": [switch]}}]}), 0),
            (json!({"onError": "continue", "commands": [failed]}), 1),
            (json!({"onError": "continue", "commands": [{"command": "doc.switch", "params": {"index": 999}}]}), 1),
        ] {
            let mut backend = Headless::default();
            let back = backend.session.docs[0].uid;
            backend.call("engine.execute", json!({"command": "file.new", "params": {}})).unwrap();
            backend.call("engine.execute", json!({"document": back, "command": "command.batch", "params": params})).unwrap();
            assert_eq!(backend.session.active, expected);
        }
    }
}

#[cfg(test)]
mod prefs_tests {
    use super::{Backend, HEADLESS_PREFS_FILE, Headless};
    use serde_json::json;

    /// Enhanced contrast set through MCP is what the next headless session starts with; without a
    /// file, or with junk in it, a session starts with the default.
    #[test]
    fn enhanced_contrast_survives_a_new_headless_session() {
        let dir = std::env::temp_dir().join(format!("figcraft-headless-prefs-{}", std::process::id()));
        let file = dir.join(HEADLESS_PREFS_FILE);
        let _ = std::fs::remove_dir_all(&dir);
        let mut first = Headless::new().with_prefs_file(file.clone());
        assert!(!first.session.prefs.enhanced_contrast, "off with nothing kept");
        let on = first.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": true}})).unwrap();
        assert_eq!(on["on"], true);
        drop(first);
        let mut second = Headless::new().with_prefs_file(file.clone());
        assert!(second.session.prefs.enhanced_contrast, "the next session starts with it on");
        second.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": false}})).unwrap();
        assert!(!Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "off is kept too");
        assert!(!Headless::new().session.prefs.enhanced_contrast, "no file: the default");
        std::fs::write(&file, "not json").unwrap();
        assert!(!Headless::new().with_prefs_file(file).session.prefs.enhanced_contrast, "junk: the default");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// When the settings file can't be written, the command still applies to the session, and its
    /// result says the value wasn't kept.
    #[test]
    fn a_contrast_that_cant_be_kept_says_so() {
        let dir = std::env::temp_dir().join(format!("figcraft-headless-prefs-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // The settings folder is a file: nothing can be written inside it.
        let blocker = dir.join("not-a-folder");
        std::fs::write(&blocker, "").unwrap();
        let mut h = Headless::new().with_prefs_file(blocker.join(HEADLESS_PREFS_FILE));
        let r = h.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": true}})).unwrap();
        assert!(h.session.prefs.enhanced_contrast, "on for this session");
        assert!(r["notKept"].as_str().is_some_and(|w| w.contains("this session only")), "the result says it wasn't kept: {r}");
        let fine = h.call("engine.execute", json!({"command": "view.autoHideNavBar", "params": {}})).unwrap();
        assert!(fine.get("notKept").is_none(), "an unrelated command reports nothing: {fine}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two sessions open at once: one turns Enhanced contrast on, then the other keeps another
    /// preference at once. The other's stale "off" isn't written over the first one's "on".
    #[test]
    fn another_sessions_preference_leaves_the_kept_contrast_alone() {
        let dir = std::env::temp_dir().join(format!("figcraft-headless-prefs-two-{}", std::process::id()));
        let file = dir.join(HEADLESS_PREFS_FILE);
        let _ = std::fs::remove_dir_all(&dir);
        let mut first = Headless::new().with_prefs_file(file.clone());
        let mut second = Headless::new().with_prefs_file(file.clone());
        first.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": true}})).unwrap();
        second.call("engine.execute", json!({"command": "view.autoHideNavBar", "params": {}})).unwrap();
        assert!(!second.session.prefs_unsaved, "the other preference was taken care of");
        assert!(Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "the first session's on is kept");
        // The second session (still "off" as far as it knows) explicitly sets off, inside a batch:
        // that is kept, and a refused value keeps nothing.
        assert!(second.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": null}})).is_err());
        assert!(Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "a refused value keeps nothing");
        let off = json!({"commands": [{"command": "pref.enhancedContrast", "params": {"on": false}}]});
        second.call("engine.execute", json!({"command": "command.batch", "params": off})).unwrap();
        assert!(!Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "an explicit off from the older session is kept");
        // A contrast step that fails inside a batch that goes on after errors keeps nothing, though
        // the batch as a whole succeeds.
        first.call("engine.execute", json!({"command": "pref.enhancedContrast", "params": {"on": true}})).unwrap();
        let failed = json!({"onError": "continue", "commands": [{"command": "pref.enhancedContrast", "params": {"on": null}}]});
        second.call("engine.execute", json!({"command": "command.batch", "params": failed})).unwrap();
        assert!(Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "a failed step keeps nothing");
        // A batch that turns it off and then fails is rolled back: the session and the file keep on.
        let aborted = json!({"commands": [{"command": "pref.enhancedContrast", "params": {"on": false}}, {"command": "does.not.exist"}]});
        assert!(first.call("engine.execute", json!({"command": "command.batch", "params": aborted})).is_err());
        assert!(first.session.prefs.enhanced_contrast, "the session is back on");
        assert!(Headless::new().with_prefs_file(file.clone()).session.prefs.enhanced_contrast, "a rolled-back batch keeps nothing");
        let leftovers = std::fs::read_dir(&dir).unwrap().filter_map(Result::ok).filter(|e| e.path() != file).count();
        assert_eq!(leftovers, 0, "no temporary files left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
