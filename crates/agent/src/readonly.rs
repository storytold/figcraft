//! The agent while the window is in Developer Mode: it reads the design, gives code and compares
//! versions, and never changes the file.
//!
//! The model is handed a tool set with nothing in it that edits ([`tool_definitions`]): FigCraft's
//! reading tools, [`READ_TOOL`] (a `run_command` limited to [`READ_COMMANDS`]) and [`OFFER_TOOL`],
//! which lists assets for the person to export with one click instead of writing them. A call to
//! anything else is refused ([`refusal`]), so a model that remembers an editing tool from earlier in
//! the conversation still changes nothing.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use figcraft_mcp::{Backend, ToolResult};

/// Runs one of [`READ_COMMANDS`].
pub const READ_TOOL: &str = "read_command";
/// Offers the person an export of assets, written only when they click Export.
pub const OFFER_TOOL: &str = "offer_export";

/// FigCraft's tools that only read the file (beside [`READ_TOOL`], [`OFFER_TOOL`] and the skills).
const READ_TOOLS: &[&str] = &["inspect_document", "get_node", "design_documents", "design_context", "component_mappings", "screenshot"];

/// The commands [`READ_TOOL`] runs: inspection, code, the handoff comparisons and the asset list.
pub const READ_COMMANDS: &[&str] = &[
    "inspect.code",
    "inspect.componentCode",
    "inspect.properties",
    "inspect.designContext",
    "inspect.assets",
    "inspect.readyForDev",
    "dev.compare",
    "version.list",
    "version.compare",
    "comment.list",
    "variable.list",
    "style.list",
];

/// The engine commands the reading tools run beside [`READ_COMMANDS`] (`design_context`,
/// `component_mappings`, `design_documents`).
const HELPER_COMMANDS: &[&str] = &["codeConnect.list", "library.list"];

/// The window methods the reading tools call beside `engine.execute`.
const READ_METHODS: &[&str] = &["document.inspect", "node.get", "ui.render", "ui.screenshot", "ui.inspect"];

/// Whether the window may run one call (`method` with `params`) for a Developer Mode turn: what
/// the reading tools send, and nothing else. The window checks every call with it, so a tool the
/// agent's own gate let through by mistake still changes nothing. `ui.render` and `ui.screenshot`
/// are let through only without a `path`, which would make them write a file.
pub fn dispatch_allows(method: &str, params: &Value) -> bool {
    match method {
        "engine.execute" => params.get("command").and_then(Value::as_str).is_some_and(|c| READ_COMMANDS.contains(&c) || HELPER_COMMANDS.contains(&c)),
        "ui.render" | "ui.screenshot" => !params.get("path").is_some_and(Value::is_string),
        m => READ_METHODS.contains(&m),
    }
}

/// What a [`READ_TOOL`] call returned that the conversation shows whole, however much of it the
/// model is sent, and its language: the code `inspect.code` made, or the changes a comparison
/// (`dev.compare`, `version.compare`) listed, as JSON.
pub fn shown_code(name: &str, args: &Value, result: &ToolResult) -> Option<(String, String)> {
    if name != READ_TOOL || result.is_error {
        return None;
    }
    let v: Value = serde_json::from_str(result.first_text()).ok()?;
    match args.get("command").and_then(Value::as_str)? {
        "inspect.code" => {
            let code = v.get("code").and_then(Value::as_str)?.to_string();
            let language = v.get("language").and_then(Value::as_str).unwrap_or_default().to_string();
            Some((language, code))
        }
        "dev.compare" | "version.compare" => Some(("json".into(), serde_json::to_string_pretty(&v).ok()?)),
        _ => None,
    }
}

/// What a model in Developer Mode is told, after the usual instructions.
pub const NOTE: &str = "Developer Mode is on: the user is inspecting this file for handoff. You read it and never change it. \
Your tools only read: you can't create, edit, select, undo or save anything, and you don't write files. If the user asks for a change, \
say that Developer Mode only inspects and that they can switch to Design (Shift+D) to edit; the instructions above about editing don't apply.\n\
- Code: `read_command` with `inspect.code` {id, language} (react, html, css, tailwind, vue, swiftui, compose, flutter…), or \
`inspect.componentCode` for a component. The user sees what `inspect.code` returns whole, in a block of its own with a Copy button: \
don't repeat or rewrite it; say briefly what it is and anything worth knowing about it.\n\
- What changed: `read_command` with `dev.compare` {id, version?} for a frame or section (since it was marked ready for dev, or since \
a saved version from `version.list`), or `version.compare` {from} for the whole file. The user sees the full result in a block of its \
own, even when yours is shortened: report the changes that matter rather than repeating every entry.\n\
- Assets: `offer_export` with the layers. It shows the user the files with an Export button; nothing is written until they click \
it, so never say the assets were exported.";

/// The current instructions for a conversation resumed in Design.
pub const LEFT_NOTE: &str = "Developer Mode is off. The user is in Design. You can use the editing tools to change the design \
as requested. This replaces any earlier Developer Mode instructions.";

/// One asset offered for export, as the panel lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OfferedAsset {
    pub id: u64,
    pub name: String,
    /// `export` (its own export settings), `icon` or `image`.
    pub kind: String,
    /// How it exports, as shown ("PNG 2x", "SVG 1x"…).
    pub exports: Vec<String>,
}

/// The tools a model gets in Developer Mode: the reading ones of `all`, the skills, [`READ_TOOL`]
/// and [`OFFER_TOOL`].
pub fn tool_definitions(all: &[Value]) -> Vec<Value> {
    let mut tools: Vec<Value> = all
        .iter()
        .filter(|t| t.get("name").and_then(Value::as_str).is_some_and(|n| READ_TOOLS.contains(&n) || n == crate::skills::TOOL_NAME))
        .cloned()
        .collect();
    tools.push(read_definition());
    tools.push(offer_definition());
    tools
}

fn annotations(title: &str) -> Value {
    json!({"title": title, "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false})
}

fn read_definition() -> Value {
    json!({
        "name": READ_TOOL,
        "title": "Read with a command",
        "description": "Run one of FigCraft's reading commands with JSON params: code for a layer (inspect.code {id, language}), a component's code (inspect.componentCode), its properties, the assets to hand over (inspect.assets), what changed (dev.compare {id, version?}, version.compare {from, to?}), the saved versions (version.list), comments, variables and styles. Returns the command's result. Nothing here changes the file.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": {"type": "string", "enum": READ_COMMANDS, "description": "The command"},
                "params": {"type": "object", "description": "Its parameters (see the description)"}
            },
            "required": ["command"]
        },
        "annotations": annotations("Read with a command"),
    })
}

fn offer_definition() -> Value {
    json!({
        "name": OFFER_TOOL,
        "title": "Offer an export",
        "description": "Show the user the assets in and under layers (those with export settings, icons as SVG, images as PNG) with an Export button. Nothing is written until they click it: say the files are ready to export, never that they were exported. Returns the assets listed.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "ids": {"type": "array", "items": {"anyOf": [{"type": "integer"}, {"type": "string"}]}, "description": "Layers (default the selection)"}
            }
        },
        "annotations": annotations("Offer an export"),
    })
}

/// Why a Developer Mode model may not run tool `name`, or `None` when it may.
pub fn refusal(name: &str, args: &Value) -> Option<String> {
    if name == READ_TOOL {
        return command(args).err();
    }
    if READ_TOOLS.contains(&name) || name == OFFER_TOOL || name == crate::skills::TOOL_NAME {
        return None;
    }
    Some(format!(
        "Developer Mode only inspects: `{name}` would change the file or act outside it. Read with `{READ_TOOL}` instead, or ask the user to switch to Design (Shift+D) to edit"
    ))
}

/// The command a [`READ_TOOL`] call names, when it is one it runs.
fn command(args: &Value) -> Result<&str, String> {
    match args.get("command").and_then(Value::as_str) {
        Some(c) if READ_COMMANDS.contains(&c) => Ok(c),
        Some(c) => Err(format!("Developer Mode only inspects: `{c}` isn't one of the reading commands ({})", READ_COMMANDS.join(", "))),
        None => Err("`command` is required".into()),
    }
}

/// Run a [`READ_TOOL`] call.
pub fn read(b: &mut dyn Backend, args: &Value) -> ToolResult {
    match command(args) {
        Ok(c) => figcraft_mcp::call_tool(b, "run_command", &json!({"command": c, "params": args.get("params").cloned().unwrap_or(Value::Null)})),
        Err(e) => ToolResult::error(e),
    }
}

/// An offer the panel shows: the assets, and the layers they were found in and under (the ids the
/// agent passed, or the selection then), which the panel lists them from again before writing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub assets: Vec<OfferedAsset>,
    pub roots: Vec<u64>,
}

/// The layers an [`OFFER_TOOL`] call names: its `ids`, else the selection in the file the call
/// reads, so the assets and the offer's roots come from the same layers.
fn offer_roots(b: &mut dyn Backend, args: &Value) -> Result<Vec<u64>, String> {
    let ids = match args.get("ids") {
        None | Some(Value::Null) => {
            let doc = b.call("document.inspect", json!({"depth": 0}))?;
            doc.get("selection").cloned().unwrap_or(Value::Null)
        }
        Some(ids @ Value::Array(_)) => ids.clone(),
        Some(_) => return Err("`ids` must be an array of layer ids".into()),
    };
    let id = |v: &Value| match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.parse::<figcraft_doc::NodeId>().ok().map(|n| n.0),
        _ => None,
    };
    ids.as_array().map_or(Some(Vec::new()), |a| a.iter().map(id).collect()).ok_or_else(|| "`ids` must be an array of layer ids".into())
}

/// Run an [`OFFER_TOOL`] call: the assets `inspect.assets` lists, for the panel to offer, and what
/// the model is told. Nothing is exported here.
pub fn offer(b: &mut dyn Backend, args: &Value) -> (ToolResult, Offer) {
    let roots = match offer_roots(b, args) {
        Ok(r) if r.is_empty() => return (ToolResult::error("no layers: select the layers or pass their ids"), Offer::default()),
        Ok(r) => r,
        Err(e) => return (ToolResult::error(e), Offer::default()),
    };
    let listed = match b.call("engine.execute", json!({"command": "inspect.assets", "params": {"ids": roots}})) {
        Ok(v) => v,
        Err(e) => return (ToolResult::error(e), Offer::default()),
    };
    let assets: Vec<OfferedAsset> = listed.get("assets").cloned().and_then(|a| serde_json::from_value(a).ok()).unwrap_or_default();
    if assets.is_empty() {
        return (ToolResult::error("no assets there: no export settings, icons or images; select the layers or pass their ids"), Offer::default());
    }
    let names: Vec<Value> = assets.iter().map(|a| json!({"id": a.id, "name": a.name, "kind": a.kind, "exports": a.exports})).collect();
    let text = json!({
        "offered": assets.len(),
        "assets": names,
        "note": "Shown to the user with an Export button. Nothing is written until they click it."
    });
    (ToolResult::json(&text), Offer { assets, roots })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_read_only_set_holds_no_tool_that_edits() {
        let tools = tool_definitions(&figcraft_mcp::tool_definitions());
        let names: Vec<&str> = tools.iter().filter_map(|t| t.get("name").and_then(Value::as_str)).collect();
        for t in &tools {
            let name = t.get("name").and_then(Value::as_str).unwrap_or("");
            // The skills tool carries no annotations; it only reads instructions.
            if name != crate::skills::TOOL_NAME {
                assert_eq!(t.pointer("/annotations/readOnlyHint"), Some(&json!(true)), "{name} only reads");
            }
            assert!(!crate::session::mutating(name, &json!({})), "{name} changes nothing");
        }
        for editing in ["run_command", "batch", "create_node", "set_properties", "select", "undo", "export", "save_file", crate::brief::TOOL_NAME] {
            assert!(!names.contains(&editing), "{editing} is left out");
        }
        assert!(names.contains(&READ_TOOL) && names.contains(&OFFER_TOOL) && names.contains(&"design_context"), "{names:?}");
    }

    /// The window, as far as an offer reads it: commands run on `0`, and its selection.
    struct Window(figcraft_engine::Session);

    impl Backend for Window {
        fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
            match method {
                "engine.execute" => self.0.execute(params["command"].as_str().unwrap_or_default(), &params["params"]).map_err(|e| e.to_string()),
                "document.inspect" => Ok(json!({"selection": self.0.selection()})),
                m => Err(format!("{m} isn't read here")),
            }
        }
        fn has_ui(&self) -> bool {
            false
        }
        fn describe(&self) -> String {
            "test".into()
        }
    }

    #[test]
    fn an_offer_keeps_the_layers_it_looked_in_not_only_the_assets_it_found() {
        let mut s = figcraft_engine::Session::new();
        let frame = s.execute("node.create", &json!({"type": "frame", "name": "Card", "width": 100, "height": 100})).expect("a frame")["id"]
            .as_u64()
            .expect("its id");
        let child = s.execute("node.create", &json!({"type": "frame", "name": "Logo", "parent": frame, "width": 20, "height": 20})).expect("a child")
            ["id"]
            .as_u64()
            .expect("its id");
        s.execute("export.add", &json!({"ids": [child]})).expect("an export setting");
        s.execute("select.set", &json!({"ids": [frame]})).expect("the frame selected");
        let mut window = Window(s);
        for args in [json!({}), json!({"ids": [frame.to_string()]})] {
            let (result, offer) = offer(&mut window, &args);
            assert!(!result.is_error, "{args}: {}", result.first_text());
            assert_eq!(offer.assets.iter().map(|a| a.id).collect::<Vec<_>>(), vec![child], "{args}: the asset under the frame");
            assert_eq!(offer.roots, vec![frame], "{args}: the frame it was found in, the selection or the id given");
        }
        window.0.execute("select.none", &json!({})).expect("nothing selected");
        assert!(offer(&mut window, &json!({})).0.is_error, "nothing to look in");
    }

    #[test]
    fn a_comparison_too_long_for_the_model_is_shown_whole() {
        let changes: Vec<Value> = (0..5_000).map(|i| json!({"layer": format!("Layer {i}"), "change": "width 100 → 120"})).collect();
        let result = ToolResult::json(&json!({"changes": changes}));
        let sent = crate::neutral::clip(result.first_text(), crate::session::TOOL_TEXT_MAX);
        assert!(!sent.contains("\"Layer 2500\""), "the model gets it shortened");
        for command in ["dev.compare", "version.compare"] {
            let (language, shown) = shown_code(READ_TOOL, &json!({"command": command}), &result).expect("shown");
            assert_eq!(language, "json");
            assert!(shown.contains("\"Layer 2500\"") && shown.contains("\"Layer 4999\""), "{command}: every change reaches the conversation");
        }
        assert!(shown_code(READ_TOOL, &json!({"command": "inspect.properties"}), &result).is_none(), "other reads stay a tool line");
    }

    #[test]
    fn only_the_reading_commands_run() {
        assert_eq!(refusal(READ_TOOL, &json!({"command": "inspect.code"})), None);
        assert!(refusal(READ_TOOL, &json!({"command": "node.delete"})).is_some());
        assert!(refusal(READ_TOOL, &json!({})).is_some());
        assert!(refusal("run_command", &json!({"command": "inspect.code"})).is_some(), "the general command tool is refused whatever it names");
        assert!(refusal("create_node", &json!({"type": "frame"})).is_some());
        assert_eq!(refusal("get_node", &json!({"id": 1})), None);
        // The window's own check: reading calls pass, edits and gestures don't.
        assert!(dispatch_allows("engine.execute", &json!({"command": "inspect.code"})));
        assert!(dispatch_allows("node.get", &json!({"id": 1})));
        // A render or screenshot is read-only until it is given a file to write.
        assert!(dispatch_allows("ui.render", &json!({})));
        assert!(dispatch_allows("ui.render", &json!({"ids": [1], "scale": 2})));
        assert!(!dispatch_allows("ui.render", &json!({"path": "x.png"})));
        assert!(dispatch_allows("ui.screenshot", &json!({})));
        assert!(!dispatch_allows("ui.screenshot", &json!({"path": "x.png"})));
        for (method, params) in [
            ("engine.execute", json!({"command": "node.create"})),
            ("engine.execute", json!({"command": "file.exportLayers"})),
            ("engine.execute", json!({})),
            ("ui.pointer", json!({})),
            ("ui.type", json!({})),
        ] {
            assert!(!dispatch_allows(method, &params), "{method} {params}");
        }
        // Every one of them exists and keeps no undo step: none of them edits.
        for c in READ_COMMANDS {
            let spec = figcraft_engine::cmd::find_command(c);
            assert!(spec.is_some_and(|s| !s.history), "{c} is a reading command");
        }
    }
}
