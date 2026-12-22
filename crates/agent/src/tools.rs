//! FigCraft's side of craft-agent: its tools ([`FigTools`]) and what the agent is told about it
//! ([`FigContext`]), for the command-line agents craft-agent starts.
//!
//! craft-agent calls a tool in one go; FigCraft's tools post control requests to the window and
//! wait for frames (a screenshot is taken while the window draws). So [`serve`] runs them on a thread
//! of its own, over the same [`Remote`] the API connections use: every call still goes through the
//! window's control queue, with its routing, screenshots and automation roots.

use std::time::Duration;

use craft_agent::{AgentContext, AgentTools, ReadOnly, Review, Roots, Shown, ToolResult, Wanted};
use serde_json::{Value, json};

use crate::bridge::Remote;

/// FigCraft's MCP tools, the design system tool and Developer Mode's own two.
pub struct FigTools {
    server: figcraft_mcp::Server,
    own: Remote,
}

impl FigTools {
    pub fn new(remote: Remote) -> Self {
        // Its own slot: every request of a call carries that call's check to the window.
        let own = remote.gated();
        Self { server: figcraft_mcp::Server::new(Box::new(own.clone())), own }
    }
}

/// A figcraft-mcp result as craft-agent takes it.
fn converted(result: &figcraft_mcp::ToolResult) -> ToolResult {
    let v = result.to_value();
    let content = v.get("content").and_then(Value::as_array).cloned().unwrap_or_default();
    ToolResult::from_content(content, result.is_error)
}

impl AgentTools for FigTools {
    fn tools(&mut self) -> Vec<Value> {
        let mut tools = figcraft_mcp::tool_definitions();
        tools.push(crate::brief::tool_definition());
        tools
    }

    /// The roots are not applied here: the window confines every request of the call to its
    /// automation roots, or to the agent folders without them, as it does for the API connections
    /// (#3866).
    /// Each control request the call makes carries `wanted`: the window drops one that is still
    /// queued once the turn was stopped or is over, and the call makes no more.
    fn call_while(&mut self, name: &str, args: &Value, roots: &Roots, wanted: &Wanted) -> ToolResult {
        self.own.set_wanted(Some(wanted.clone()));
        let result = self.call(name, args, roots);
        self.own.set_wanted(None);
        result
    }

    fn call(&mut self, name: &str, args: &Value, _roots: &Roots) -> ToolResult {
        if name == crate::readonly::READ_TOOL {
            let result = crate::readonly::read(&mut self.own, args);
            let out = converted(&result);
            return match crate::readonly::shown_code(name, args, &result) {
                Some((language, code)) => out.showing(Shown::Code { language, code }),
                None => out,
            };
        }
        if name == crate::readonly::OFFER_TOOL {
            let (result, offer) = crate::readonly::offer(&mut self.own, args);
            let out = converted(&result);
            return match serde_json::to_value(&offer) {
                Ok(card) if !offer.assets.is_empty() => out.showing(Shown::App(card)),
                _ => out,
            };
        }
        if name == crate::brief::TOOL_NAME {
            let (text, ok) = crate::brief::call(&mut self.own, args);
            return if ok { ToolResult::text(text) } else { ToolResult::error(text) };
        }
        // As figcraft-mcp's server runs it for an outside agent: a tool that panics fails alone.
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
        let Some(answer) = self.server.handle(msg) else { return ToolResult::error(format!("`{name}` gave no answer")) };
        match answer.get("result") {
            Some(r) => ToolResult::from_content(
                r.get("content").and_then(Value::as_array).cloned().unwrap_or_default(),
                r.get("isError").and_then(Value::as_bool).unwrap_or(false),
            ),
            None => ToolResult::error(answer.pointer("/error/message").and_then(Value::as_str).unwrap_or("the tool failed")),
        }
    }
}

/// Answer craft-agent's tool calls with [`FigTools`] over `remote` until the agent side is gone.
pub fn serve(bridge: craft_agent::bridge::Bridge, remote: Remote) {
    let mut tools = FigTools::new(remote);
    // Not confined here: the window confines each request to the agent folders (#3866).
    let roots = Roots::default();
    while bridge.serve_wait(&mut tools, &roots, Duration::from_secs(60)).is_some() {}
}

/// What a command-line agent is told about FigCraft and how its calls are gated.
pub struct FigContext;

impl AgentContext for FigContext {
    fn app_id(&self) -> &str {
        "figcraft"
    }

    fn app_name(&self) -> &str {
        "FigCraft"
    }

    fn agent_name(&self) -> String {
        crate::AGENT_NAME.to_string()
    }

    fn instructions(&self) -> String {
        crate::session::app_rules()
    }

    /// What figcraft-mcp's server says when it is reached through the open window.
    fn mcp_instructions(&self) -> Option<String> {
        Some(format!("{} Backend: the open window.", figcraft_mcp::INSTRUCTIONS))
    }

    fn approval(&self, tool: &str, args: &Value) -> Option<String> {
        crate::session::approval(tool, args)
    }

    fn mutating(&self, tool: &str, args: &Value) -> bool {
        // The design system tool changes the file when it is given a spec or a brief.
        crate::session::mutating(tool, args) || (tool == crate::brief::TOOL_NAME && (args.get("spec").is_some() || args.get("brief").is_some()))
    }

    fn tool_title(&self, tool: &str, args: &Value) -> String {
        crate::session::tool_title(tool, args)
    }

    fn skills(&self) -> Vec<craft_agent::Skill> {
        crate::skills::builtins()
    }

    fn read_only(&self) -> Option<ReadOnly> {
        Some(crate::readonly::set())
    }

    fn read_only_refusal(&self, tool: &str, args: &Value) -> Option<String> {
        crate::readonly::refusal(tool, args)
    }

    fn review(&self) -> Option<Review> {
        Some(Review::new("screenshot", json!({}), crate::session::REVIEW_PROMPT))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::ChatEvent;

    #[test]
    fn developer_mode_cards_reach_the_panel_from_a_command_line_agent() {
        let mut s = figcraft_engine::Session::new();
        let f = s.execute("node.create", &json!({"type": "frame", "name": "Card", "width": 200, "height": 120})).expect("a frame")["id"]
            .as_u64()
            .expect("its id");
        s.execute("export.add", &json!({"ids": [f]})).expect("an export setting");
        let (window, remote) = crate::bridge::pair("Test", Arc::new(|| {}));
        let (bridge, agent_side) = craft_agent::bridge::pair(Arc::new(|| {}));
        std::thread::spawn(move || serve(bridge, remote));
        let agent = std::thread::spawn(move || {
            let offer = agent_side.call(crate::readonly::OFFER_TOOL, &json!({"ids": [f]}));
            let code = agent_side.call(crate::readonly::READ_TOOL, &json!({"command": "inspect.code", "params": {"id": f, "language": "react"}}));
            (offer, code)
        });
        // The window: every control request runs on the session, as the app runs it.
        while !agent.is_finished() {
            let Ok(call) = window.calls.recv_timeout(Duration::from_millis(20)) else { continue };
            let answer = s.execute(call.params["command"].as_str().unwrap_or_default(), &call.params["params"]).map_err(|e| e.to_string());
            let _ = call.reply.send(answer);
        }
        let (offer, code) = agent.join().expect("the agent's calls end");
        assert!(!offer.is_error && !code.is_error, "{} {}", offer.joined_text(), code.joined_text());
        let cards: Vec<ChatEvent> =
            offer.shown.into_iter().chain(code.shown).filter_map(|shown| crate::session::from_cli(craft_agent::ChatEvent::Shown(shown))).collect();
        assert!(
            cards.iter().any(|c| matches!(c, ChatEvent::ExportOffer(o) if o.assets.iter().any(|a| a.id == f) && o.roots == vec![f])),
            "the offer becomes the Export card"
        );
        assert!(cards.iter().any(|c| matches!(c, ChatEvent::Code { code, .. } if !code.is_empty())), "the code is shown whole");
    }
}
