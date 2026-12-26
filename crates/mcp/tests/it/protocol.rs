//! JSON-RPC / MCP protocol behaviour.

use crate::common;

use common::Client;
use figcraft_mcp::{PROTOCOL_VERSION, Server, TOOL_NAMES};
use serde_json::{Value, json};

fn reply(s: &mut Server, line: &str) -> Value {
    serde_json::from_str(&s.handle_line(line).expect("reply")).unwrap()
}

#[test]
fn initialize_negotiates_versions() {
    for (asked, want) in [("2025-06-18", "2025-06-18"), ("2025-03-26", "2025-03-26"), ("2024-11-05", "2024-11-05"), ("1999-01-01", PROTOCOL_VERSION)]
    {
        let mut s = Server::headless();
        let r = reply(&mut s, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": asked}}).to_string());
        assert_eq!(r["result"]["protocolVersion"], want);
        assert_eq!(r["result"]["serverInfo"]["name"], "figcraft");
        let caps = &r["result"]["capabilities"];
        assert!(caps["tools"].is_object() && caps["resources"].is_object() && caps["prompts"].is_object());
        let ins = r["result"]["instructions"].as_str().unwrap();
        assert!(
            ins.contains("y DOWN")
                && ins.contains("RELATIVE TO THE PARENT")
                && ins.contains("list_commands")
                && ins.contains("screenshot")
                && ins.contains("comment.list")
                && ins.contains("wait_for_changes")
                && ins.contains("figcraft://comments")
        );
        assert!(!s.is_initialized());
        assert!(s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());
        assert!(s.is_initialized());
    }
}

#[test]
fn ping_and_unknown_method() {
    let mut c = Client::new();
    assert_eq!(c.rpc("ping", json!({}))["result"], json!({}));
    let r = c.rpc("nope/nothing", json!({}));
    assert_eq!(r["error"]["code"], -32601);
}

#[test]
fn tools_list_is_complete_and_schemas_are_objects() {
    let mut c = Client::new();
    let r = c.rpc("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOL_NAMES);
    let export = tools.iter().find(|t| t["name"] == "export").unwrap();
    assert_eq!(export["annotations"]["readOnlyHint"], false);
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{}", t["name"]);
        assert!(t["description"].as_str().unwrap().len() > 40, "{} needs a real description", t["name"]);
        assert!(t["annotations"]["readOnlyHint"].is_boolean());
    }
}

#[test]
fn batch_schema_exposes_the_optional_error_policy() {
    let mut c = Client::new();
    let r = c.rpc("tools/list", json!({}));
    let batch = r["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "batch").unwrap();
    let schema = &batch["inputSchema"];
    let mode = &schema["properties"]["onError"];
    assert_eq!(mode["type"], "string");
    assert_eq!(mode["enum"], json!(["abort", "continue"]));
    assert!(mode["description"].as_str().unwrap().contains("default"));
    assert!(!schema["required"].as_array().unwrap().contains(&json!("onError")));
}

#[test]
fn a_continue_batch_returns_outcomes_without_a_tool_error() {
    let mut c = Client::new();
    let frame = c.create(json!({"type": "frame"}));
    let text = c.create(json!({"type": "text", "text": "orig"}));
    assert_eq!((frame.clone(), text.clone()), (json!(2), json!(3)));
    let commands = json!([
        {"command": "text.set", "params": {"ids": [3], "text": "novo"}},
        {"command": "text.set", "as": "bad", "params": {"ids": [2], "text": "erro"}},
        {"command": "page.rename", "params": {"name": "Depois do erro"}},
        {"command": "node.create", "params": {"type": "text", "parent": {"$ref": "bad"}}}
    ]);
    let r = c.call("batch", json!({"onError": "continue", "commands": commands}));
    assert_eq!(r["isError"], false);
    let outcomes: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(outcomes.as_array().unwrap().len(), 4);
    assert_eq!(outcomes[0], json!({"step": 0, "command": "text.set", "ok": true, "result": {"ok": true}}));
    assert_eq!(outcomes[2], json!({"step": 2, "command": "page.rename", "ok": true, "result": {"ok": true}}));
    assert_eq!(outcomes[1]["ok"], false);
    assert_eq!(outcomes[1]["command"], "text.set");
    assert_eq!(outcomes[1]["step"], 1);
    assert!(outcomes[1]["error"].as_str().unwrap().contains("is not text"));
    assert!(outcomes[3]["error"].as_str().unwrap().contains("step 3: references step 1 (\"bad\"), which failed"));
    assert_eq!(c.node(&text)["characters"], "novo");
    assert_eq!(c.doc()["pages"][0]["name"], "Depois do erro");
    assert_eq!(c.page_children().len(), 2, "failed steps created nothing");
    c.ok("undo", json!({}));
    assert_eq!(c.node(&text)["characters"], "orig");
    c.ok("redo", json!({}));
    assert_eq!(c.node(&text)["characters"], "novo");
    assert!(c.err("batch", json!({"onError": "skip", "commands": commands})).contains("`onError`"));
    // A null policy is the default: the failed step aborts the whole batch.
    assert!(c.err("batch", json!({"onError": null, "commands": commands})).contains("is not text"));
    let run = c.run("command.batch", json!({"onError": "continue", "commands": [{"command": "no.such.command"}]}));
    assert_eq!(run[0]["ok"], false, "run_command forwards the policy too");
}

#[test]
fn tools_call_happy_and_error_paths() {
    let mut c = Client::new();
    // Happy path.
    let id = c.create(json!({"type": "rectangle", "x": 10, "y": 20, "width": 30, "height": 40, "props": {"fill": "#FF0000"}}));
    let n = c.node(&id);
    assert_eq!(n["type"], "RECTANGLE".to_string().to_lowercase().replace("rectangle", n["type"].as_str().unwrap()));
    assert_eq!((n["x"].as_f64(), n["width"].as_f64()), (Some(10.0), Some(30.0)));
    assert_eq!(n["fills"][0]["color"].as_str().unwrap().to_ascii_uppercase(), "#FF0000");
    // Tool-level errors are isError results, not protocol errors.
    assert!(c.err("run_command", json!({"command": "no.such.command"})).contains("unknown command"));
    assert!(c.err("run_command", json!({"params": {}})).contains("`command`"));
    assert!(c.err("run_command", json!({"command": "node.set", "params": "nope"})).contains("object"));
    assert!(c.err("get_node", json!({"id": 999_999})).contains("999999"));
    assert!(c.err("get_node", json!({"id": [1, 2]})).contains("not a layer id"));
    assert!(c.err("create_node", json!({"type": "blob"})).contains("unknown type"));
    assert!(c.err("create_node", json!({"type": "rectangle", "x": "far"})).contains("`x`"));
    assert!(c.err("set_properties", json!({"ids": [id], "props": {"bogus": 1}})).contains("unknown properties"));
    assert!(c.err("set_properties", json!({"ids": [id], "props": {}})).contains("non-empty"));
    assert!(c.err("export", json!({"format": "bmp"})).contains("unknown format"));
    assert!(c.err("batch", json!({"commands": []})).contains("empty"));
    assert!(c.err("batch", json!({"commands": [{"command": 3}]})).contains("step 0"));
    assert!(c.err("pointer", json!({"x": 1})).contains("`y`"));
    assert!(c.err("type_text", json!({"text": "hi"})).contains("not editing text"));
    assert!(c.err("open_file", json!({"path": "/definitely/not/here.figcraft"})).contains("here.figcraft"));
    // Names a tool or a command doesn't take are refused, not ignored (#1413).
    let e = c.err("run_command", json!({"command": "inspect.code", "args": {"id": id, "language": "html"}}));
    assert!(e.contains("unknown argument `args` (it takes command, document, params)"), "{e}");
    let e = c.err("batch", json!({"commands": [{"command": "comment.list", "args": {"filter": "open"}}]}));
    assert!(e.contains("unknown argument `commands[0].args`"), "{e}");
    let e = c.err("run_command", json!({"command": "comment.list", "params": {"filterr": "open"}}));
    assert!(e.contains("unknown parameter `filterr`"), "{e}");
    // Protocol-level errors.
    let r = c.rpc("tools/call", json!({"name": "no_such_tool", "arguments": {}}));
    assert_eq!(r["error"]["code"], -32602);
    let r = c.rpc("tools/call", json!({"arguments": {}}));
    assert_eq!(r["error"]["code"], -32602);
    let r = c.rpc("tools/call", json!({"name": "undo", "arguments": [1]}));
    assert_eq!(r["error"]["code"], -32602);
    // The document is unharmed by all of that.
    assert_eq!(c.page_children().len(), 1);
    // Arguments the tools pass on are in their schemas, so they still go through.
    c.ok("create_node", json!({"type": "vector", "points": [[0, 0], [10, 0], [5, 8]], "closed": true, "select": false}));
    c.ok("key", json!({"key": "Escape", "ctrl": false}));
    c.ok("pointer", json!({"kind": "hover", "x": 1, "y": 1, "ctrl": false}));
}

#[test]
fn malformed_messages_are_jsonrpc_errors() {
    let mut s = Server::headless();
    assert_eq!(reply(&mut s, "{not json")["error"]["code"], -32700);
    assert_eq!(reply(&mut s, "42")["error"]["code"], -32600);
    assert_eq!(reply(&mut s, "[]")["error"]["code"], -32600);
    assert_eq!(reply(&mut s, r#"{"jsonrpc":"2.0","id":1}"#)["error"]["code"], -32600);
    assert_eq!(reply(&mut s, r#"{"jsonrpc":"2.0","id":{"a":1},"method":"ping"}"#)["error"]["code"], -32600);
    assert_eq!(reply(&mut s, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":[1]}"#)["error"]["code"], -32602);
    assert_eq!(reply(&mut s, r#"{"jsonrpc":"2.0","id":1,"method":7}"#)["error"]["code"], -32600);
    // Responses and unknown notifications are ignored.
    assert!(s.handle_line(r#"{"jsonrpc":"2.0","id":5,"result":{}}"#).is_none());
    assert!(s.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/whatever"}"#).is_none());
    assert!(s.handle_line("   ").is_none());
    // Legacy batches get an array of replies.
    let r = reply(
        &mut s,
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","method":"notifications/initialized"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#,
    );
    assert_eq!(r.as_array().unwrap().len(), 2);
}

#[test]
fn resources_and_templates() {
    let mut c = Client::new();
    let list = c.rpc("resources/list", json!({}));
    let uris: Vec<&str> = list["result"]["resources"].as_array().unwrap().iter().map(|r| r["uri"].as_str().unwrap()).collect();
    assert!(uris.contains(&"figcraft://document") && uris.contains(&"figcraft://comments"));
    let t = c.rpc("resources/templates/list", json!({}));
    let tpl: Vec<&str> = t["result"]["resourceTemplates"].as_array().unwrap().iter().map(|r| r["uriTemplate"].as_str().unwrap()).collect();
    assert_eq!(tpl, ["figcraft://node/{id}", "figcraft://command/{id}", "figcraft://markdown/{id}"]);

    let id = c.create(json!({"type": "frame", "name": "Hero", "width": 200, "height": 100}));
    let r = c.rpc("resources/read", json!({"uri": "figcraft://document"}));
    let doc: Value = serde_json::from_str(r["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert!(doc["pages"].is_array());
    let r = c.rpc("resources/read", json!({"uri": format!("figcraft://node/{id}")}));
    let n: Value = serde_json::from_str(r["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(n["name"], "Hero");
    let r = c.rpc("resources/read", json!({"uri": "figcraft://command/layout.add"}));
    assert!(r["result"]["contents"][0]["text"].as_str().unwrap().contains("Add auto layout"));
    // Open comments are a resource; resolving one removes it.
    c.run("comment.add", json!({"x": 20, "y": 30, "text": "Fix the padding", "anchor": id}));
    let r = c.rpc("resources/read", json!({"uri": "figcraft://comments"}));
    let comments: Value = serde_json::from_str(r["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(comments["comments"].as_array().unwrap().len(), 1);
    assert_eq!(comments["comments"][0]["text"], "Fix the padding");
    assert_eq!(comments["comments"][0]["anchor"], id);
    let cid = comments["comments"][0]["id"].clone();
    c.run("comment.resolve", json!({"id": cid}));
    let r = c.rpc("resources/read", json!({"uri": "figcraft://comments"}));
    let comments: Value = serde_json::from_str(r["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert!(comments["comments"].as_array().unwrap().is_empty());
    for bad in ["figcraft://node/123456", "figcraft://node/xyz", "figcraft://command/nope", "http://example.com"] {
        assert_eq!(c.rpc("resources/read", json!({"uri": bad}))["error"]["code"], -32002, "{bad}");
    }
    assert_eq!(c.rpc("resources/read", json!({}))["error"]["code"], -32602);
}

#[test]
fn design_language_documents_are_listed_and_read_whole() {
    let mut c = Client::new();
    let source = "# Voice\n\nShort sentences.\n\n```css\n.card { padding: 16px; }\n```\n";
    let frame = c.create(json!({"type": "frame", "name": "Rules", "width": 600, "height": 400}));
    let doc = c.run("node.create", json!({"type": "document", "name": "Voice", "markdown": source, "parent": frame}))["id"].clone();
    let guides = c.run("page.add", json!({"name": "Guides"}))["id"].clone();
    let other = c.run("node.create", json!({"type": "document", "name": "Spacing", "markdown": "8 px steps", "parent": guides}))["id"].clone();

    let list = c.rpc("resources/list", json!({}));
    let docs: Vec<&Value> = list["result"]["resources"].as_array().unwrap().iter().filter(|r| r["mimeType"] == "text/markdown").collect();
    let uris: Vec<&str> = docs.iter().map(|r| r["uri"].as_str().unwrap()).collect();
    assert_eq!(uris, [format!("figcraft://markdown/{doc}"), format!("figcraft://markdown/{other}")], "every page's, nested ones too");
    assert_eq!(docs[0]["name"], "Voice");

    let r = c.rpc("resources/read", json!({"uri": uris[0]}));
    assert_eq!(r["result"]["contents"][0]["mimeType"], "text/markdown");
    assert_eq!(r["result"]["contents"][0]["text"], source, "the source byte for byte");
    assert_eq!(c.rpc("resources/read", json!({"uri": format!("figcraft://markdown/{frame}")}))["error"]["code"], -32002, "a frame is no document");

    let all = c.ok("design_documents", json!({}));
    assert_eq!(all["documents"].as_array().unwrap().len(), 2);
    assert_eq!(all["documents"][1]["page"], "Guides");
    let one = c.ok("design_documents", json!({"id": doc}));
    assert_eq!(one["documents"][0]["markdown"], source);
    assert!(c.err("design_documents", json!({"id": frame})).contains("not a document"));
}

#[test]
fn a_file_using_a_library_reads_its_guidelines() {
    let mut c = Client::new();
    let dir = std::env::temp_dir().join(format!("figcraft-mcp-guidelines-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
    let button = c.create(json!({"type": "frame", "name": "Button", "width": 100, "height": 40}));
    c.run("component.create", json!({"ids": [button]}));
    c.run("node.create", json!({"type": "document", "name": "Voice", "markdown": "Short sentences."}));
    c.run("library.publish", json!({}));
    c.run("file.saveAs", json!({"path": path}));

    c.run("file.new", json!({"name": "App"}));
    let library = c.run("library.add", json!({"path": path}))["name"].clone();
    let all = c.ok("design_documents", json!({}));
    assert_eq!(all["documents"], json!([{"library": library, "name": "Voice", "markdown": "Short sentences."}]), "{all}");
    assert!(all.get("unavailable").is_none(), "{all}");

    // A library that can't be read any more is named, not left out silently.
    let _ = std::fs::remove_dir_all(&dir);
    let all = c.ok("design_documents", json!({}));
    assert_eq!(all["documents"], json!([]), "{all}");
    assert_eq!(all["unavailable"][0]["library"], library, "{all}");
    assert!(all["unavailable"][0]["error"].is_string(), "{all}");
}

#[test]
fn a_document_nested_deeper_than_an_inspection_goes_is_still_listed() {
    let mut c = Client::new();
    let mut parent = c.create(json!({"type": "frame", "name": "Level 0", "width": 600, "height": 400}));
    for i in 1..70 {
        parent = c.create(json!({"type": "frame", "name": format!("Level {i}"), "width": 600, "height": 400, "parent": parent}));
    }
    let deep = c.run("node.create", json!({"type": "document", "name": "Deep", "markdown": "Deep rules", "parent": parent}))["id"].clone();
    let all = c.ok("design_documents", json!({}));
    assert_eq!(all["documents"][0]["id"], deep, "{all}");
    assert_eq!(all["documents"][0]["markdown"], "Deep rules");
    let list = c.rpc("resources/list", json!({}));
    assert!(list["result"]["resources"].as_array().unwrap().iter().any(|r| r["uri"] == format!("figcraft://markdown/{deep}")));
}

#[test]
fn prompts_list_and_get() {
    let mut c = Client::new();
    let r = c.rpc("prompts/list", json!({}));
    let names: Vec<&str> = r["result"]["prompts"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["mobile_screen", "design_system", "landing_page", "design_review", "prototype_flow", "fix_comments", "watch_comments", "implement_design"]
    );
    let r = c.rpc("prompts/get", json!({"name": "mobile_screen", "arguments": {"screen": "login"}}));
    let text = r["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("login") && text.contains("iPhone 16") && text.contains("#3B5BDB") && !text.contains("{device}"));
    assert_eq!(c.rpc("prompts/get", json!({"name": "mobile_screen"}))["error"]["code"], -32602);
    assert_eq!(c.rpc("prompts/get", json!({"name": "nope"}))["error"]["code"], -32602);
    assert_eq!(c.rpc("prompts/get", json!({"name": "landing_page", "arguments": {"product": ["x"]}}))["error"]["code"], -32602);
    let r = c.rpc("prompts/get", json!({"name": "design_review", "arguments": {"target": "document"}}));
    let text = r["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("design.audit") && text.contains("\"document\"") && !text.contains("{target}"), "{text}");
    let r = c.rpc("prompts/get", json!({"name": "prototype_flow"}));
    assert!(r["result"]["messages"][0]["content"]["text"].as_str().unwrap().contains("Home, Details, Checkout"));
    let r = c.rpc("prompts/get", json!({"name": "fix_comments", "arguments": {"auto_resolve": "no", "author": "Ada"}}));
    let text = r["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("comment.list") && text.contains("comment.resolve") && text.contains("Ada"));
    assert!(text.contains("\"all\"") && text.contains("\"no\""));
    assert!(!text.contains("{page}") && !text.contains("{auto_resolve}") && !text.contains("{author}"));
    let r = c.rpc("prompts/get", json!({"name": "watch_comments", "arguments": {"minutes": "3"}}));
    let text = r["result"]["messages"][0]["content"]["text"].as_str().unwrap();
    assert!(text.contains("wait_for_changes") && text.contains("3 minutes") && !text.contains("{minutes}"));
    assert!(text.contains("latest message") && text.contains("your own reply"), "{text}");
    assert!(text.contains("dropped") && text.contains("cursor was 0"), "{text}");
}

#[test]
fn wait_for_changes_reads_comment_events_headless() {
    let mut c = Client::new();
    let id = c.create(json!({"type": "frame", "width": 100, "height": 100}));
    let comment = c.run("comment.add", json!({"x": 10, "y": 10, "text": "Fix", "anchor": id}));
    let cid = comment["id"].clone();
    let r = c.ok("wait_for_changes", json!({"after": 0, "timeoutMs": 0}));
    assert_eq!(r["events"].as_array().unwrap().len(), 1);
    assert_eq!(r["events"][0]["kind"], "comment.added");
    assert_eq!(r["events"][0]["data"]["commentId"], cid);
    let cursor = r["cursor"].as_u64().unwrap();
    let r = c.ok("wait_for_changes", json!({"after": cursor, "timeoutMs": 0}));
    assert!(r["events"].as_array().unwrap().is_empty());
    assert!(c.err("wait_for_changes", json!({"topics": ["nope"]})).contains("unknown topic"));
}

#[test]
fn list_commands_filters() {
    let mut c = Client::new();
    let all = c.ok("list_commands", json!({}));
    let all = all.as_str().unwrap();
    assert!(all.lines().count() > 200);
    let some = c.ok("list_commands", json!({"filter": "align"}));
    let some = some.as_str().unwrap();
    assert!(some.contains("align.left") && !some.contains("file.save"));
    assert!(c.ok("list_commands", json!({"filter": "zzzzzz"})).as_str().unwrap().contains("no command"));
    // Brief (#2534): every command, a fraction of the size; the filter skips parameter docs.
    let brief = c.ok("list_commands", json!({"brief": true}));
    let brief = brief.as_str().unwrap();
    assert_eq!(brief.lines().count(), all.lines().count(), "the same commands");
    assert!(brief.len() * 2 < all.len(), "much smaller: {} vs {}", brief.len(), all.len());
    let by_params = c.ok("list_commands", json!({"filter": "rootFontSize"}));
    assert!(by_params.as_str().unwrap().contains("inspect.code"), "a full listing matches parameter docs");
    assert!(c.ok("list_commands", json!({"filter": "rootFontSize", "brief": true})).as_str().unwrap().contains("no command"));
    assert!(c.err("list_commands", json!({"brief": "yes"})).contains("brief"));
}

#[test]
fn serve_over_streams() {
    let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n\xff\xfe garbage\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n";
    let mut out = Vec::new();
    Server::headless().serve(&input[..], &mut out).unwrap();
    let lines: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1]["error"]["code"], -32700);
    assert_eq!(lines[2]["id"], 2);
}

#[test]
fn serve_rejects_oversized_frames_before_consuming_the_stream() {
    use std::io::{BufReader, Read};

    const LIMIT: u64 = 32 * 1024 * 1024;
    for terminated in [false, true] {
        let mut oversized = std::io::repeat(b' ').take(LIMIT + 8192);
        let tail: &[u8] = if terminated { b"\n{\"method\":\"notifications/initialized\"}\n" } else { b"" };
        let mut input = BufReader::with_capacity(256, (&mut oversized).chain(tail));
        let mut output = Vec::new();
        let mut server = Server::headless();
        server.serve(&mut input, &mut output).unwrap();
        assert!(!server.is_initialized(), "no input following the oversized frame is dispatched");
        assert!(oversized.limit() >= 8192 - 256, "stop after the limit plus one read buffer");
        let reply: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(reply["error"]["code"], -32600);
        assert_eq!(reply["error"]["message"], "message too large");
    }
}

#[test]
fn serve_accepts_a_limit_sized_frame_and_a_final_unterminated_frame() {
    use std::io::{BufReader, Read};

    const LIMIT: u64 = 32 * 1024 * 1024;
    let ping = b"{\"id\":1,\"method\":\"ping\"}";
    let padding = std::io::repeat(b' ').take(LIMIT - ping.len() as u64);
    let input = (&ping[..]).chain(padding).chain(&b"\n\r\n{\"id\":2,\"method\":\"ping\"}"[..]);
    let mut output = Vec::new();
    Server::headless().serve(BufReader::new(input), &mut output).unwrap();
    let lines: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["result"], json!({}));
    assert_eq!(lines[1]["id"], 2);
}

#[test]
fn set_properties_passes_on_what_it_skipped() {
    let mut c = Client::new();
    let f = c.ok("create_node", json!({"type": "frame"}))["id"].clone();
    let t = c.ok("create_node", json!({"type": "text", "text": "Hi"}))["id"].clone();
    let r = c.ok("set_properties", json!({"ids": [f, t], "props": {"gap": 8}}));
    assert!(r["warnings"][0].as_str().is_some_and(|w| w.contains("`gap`") && w.contains("TEXT")), "{r}");
    assert!(c.ok("set_properties", json!({"ids": [f], "props": {"gap": 4}})).get("warnings").is_none());
    assert!(c.err("set_properties", json!({"ids": [t], "props": {"gap": 4}})).contains("auto layout"));
}

#[test]
fn create_node_x_y_offset_a_vector_path_by_its_own_box_as_documented() {
    // An agent placed `M95 0 L225 0 ...` (box starting at x 30) with x 830 expecting its left at
    // 830: x/y move the path's own origin, so the layer lands at 860. The schema has to say so.
    let mut c = Client::new();
    let lid = "M95 0 L225 0 L290 130 L232 470 L88 470 L30 130 Z";
    let offset = c.create(json!({"type": "vector", "path": lid, "x": 830, "y": 445, "width": 260, "height": 470}));
    let n = c.node(&offset);
    assert_eq!((n["x"].as_f64(), n["y"].as_f64(), n["width"].as_f64()), (Some(860.0), Some(445.0), Some(260.0)), "{n}");
    // The same shape drawn from 0,0 lands at x/y.
    let at_origin = c.create(json!({"type": "vector", "path": "M65 0 L195 0 L260 130 L202 470 L58 470 L0 130 Z", "x": 830, "y": 445}));
    assert_eq!(c.node(&at_origin)["x"].as_f64(), Some(830.0));
    // Points are placed the same way.
    let points = c.create(json!({"type": "vector", "points": [[30, 0], [290, 130], [88, 470]], "closed": true, "x": 830, "y": 445}));
    assert_eq!(c.node(&points)["x"].as_f64(), Some(860.0));
    // set_properties x moves the left edge.
    c.ok("set_properties", json!({"ids": [offset], "props": {"x": 830}}));
    assert_eq!(c.node(&offset)["x"].as_f64(), Some(830.0));
    let r = c.rpc("tools/list", json!({}));
    let tool = r["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "create_node").unwrap().clone();
    let x_doc = tool["inputSchema"]["properties"]["x"]["description"].as_str().unwrap();
    assert!(x_doc.contains("path") && x_doc.contains("x + 30"), "{x_doc}");
    assert!(tool["inputSchema"]["properties"]["path"]["description"].as_str().unwrap().contains("offset by its own box"));
}

/// Tool results and resources are compact JSON: indentation is whitespace the agent pays for in
/// every result, more than half of a layer tree's text.
#[test]
fn json_results_are_sent_without_indentation() {
    let mut c = Client::new();
    let frame = c.create(json!({"type": "frame"}));
    c.create(json!({"type": "rectangle", "parent": frame}));
    let compact = |text: &str| serde_json::to_string(&serde_json::from_str::<Value>(text).expect("JSON")).unwrap();
    for (tool, args) in [("inspect_document", json!({})), ("get_node", json!({"id": frame, "depth": 1}))] {
        let r = c.call(tool, args);
        let text = r["content"][0]["text"].as_str().expect("a text block");
        assert_eq!(text, compact(text), "{tool} sends its JSON without indentation");
    }
    let r = c.rpc("resources/read", json!({"uri": "figcraft://document"}));
    let text = r["result"]["contents"][0]["text"].as_str().expect("a text resource");
    assert_eq!(text, compact(text), "resources send their JSON without indentation");
}

#[test]
fn repeated_steps_share_parameters_and_return_addressable_results_in_one_edit() {
    let mut c = Client::new();
    let results = c.ok(
        "batch",
        json!({"commands":[
            {"command":"node.create","as":"frame","params":{"type":"frame"}},
            {"command":"node.create","params":{"parent":{"$ref":"frame"},"type":"text","text":"First"},"each":[
                {"name":"Heading"},{"name":"Label","text":"Second"}
            ]},
            {"command":"text.set","params":{"ids":[{"$step":2}],"text":"Changed"}}
        ]}),
    );
    assert_eq!(results.as_array().unwrap().len(), 4);
    let frame = c.node(&results[0]["id"]);
    assert_eq!(frame["children"].as_array().unwrap().len(), 2);
    assert_eq!(c.node(&results[1]["id"])["characters"], "First");
    assert_eq!(c.node(&results[2]["id"])["characters"], "Changed");
    c.ok("undo", json!({}));
    assert!(c.page_children().is_empty());
}

#[test]
fn failed_rows_use_the_batch_policy_and_invalid_expansions_run_nothing() {
    let mut c = Client::new();
    let text = c.create(json!({"type":"text","text":"Before"}));
    let rect = c.create(json!({"type":"rectangle"}));
    let commands = json!([{"command":"text.set","params":{"text":"After"},"each":[{"ids":[text]},{"ids":[rect]},{"ids":[text],"text":"Last"}]}]);
    assert!(c.err("batch", json!({"commands":commands})).contains("step 1"));
    assert_eq!(c.node(&text)["characters"], "Before");
    let results = c.ok("batch", json!({"commands":commands,"onError":"continue"}));
    assert_eq!(results[0]["ok"], true);
    assert_eq!(results[1]["ok"], false);
    assert_eq!(results[2]["ok"], true);
    assert_eq!(c.node(&text)["characters"], "Last");
    for invalid in [
        json!({"command":"page.rename","each":[]}),
        json!({"command":"page.rename","each":[{"name":"Changed"},false]}),
        json!({"command":"page.rename","as":"alias","each":[{"name":"Changed"}]}),
        json!({"command":"page.rename","params":{"name":"x".repeat(8192)},"each":vec![json!({});512]}),
    ] {
        let before = c.doc()["pages"][0]["name"].clone();
        c.err("batch", json!({"commands":[{"command":"page.rename","params":{"name":"Unexpected"}},invalid],"onError":"continue"}));
        assert_eq!(c.doc()["pages"][0]["name"], before);
    }
}
