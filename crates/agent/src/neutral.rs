//! The conversation in a provider-neutral shape: messages made of text, image, tool-call and
//! tool-result blocks. Each adapter translates these to its wire format, so switching provider
//! keeps the history.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// One image travelling with a message: base64 data and its media type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub data: String,
}

/// A piece of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Text(String),
    /// What the app attached to a request (the design context): sent as text, but shortened
    /// before the person's own words when the conversation outgrows the context window.
    Context(String),
    Image(Image),
    /// The model asked for a tool.
    ToolCall {
        id: String,
        name: String,
        args: Value,
        /// Needed only within the active turn. Never save it with the conversation.
        #[serde(skip)]
        signature: Option<String>,
    },
    /// What the tool returned, for the model to read on the next step.
    ToolResult {
        id: String,
        name: String,
        ok: bool,
        text: String,
        images: Vec<Image>,
    },
}

impl From<&crate::Invocation> for Block {
    fn from(call: &crate::Invocation) -> Self {
        Self::ToolCall { id: call.id.clone(), name: call.name.clone(), args: call.args.clone(), signature: call.signature.clone() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub blocks: Vec<Block>,
}

impl Message {
    pub fn user_text(text: impl Into<String>) -> Self {
        Self { role: Role::User, blocks: vec![Block::Text(text.into())] }
    }

    /// The message as plain text (`None` when it holds anything but text).
    pub fn as_text(&self) -> Option<String> {
        let mut out = String::new();
        for block in &self.blocks {
            match block {
                Block::Text(t) | Block::Context(t) => out.push_str(t),
                _ => return None,
            }
        }
        Some(out)
    }
}

/// The MCP tool definitions as OpenAI Chat Completions tools.
pub fn openai_tools(defs: &[Value]) -> Vec<Value> {
    defs.iter()
        .filter_map(|d| {
            let name = d.get("name")?.as_str()?;
            Some(json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": d.get("description").and_then(Value::as_str).unwrap_or(""),
                    "parameters": d.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
                }
            }))
        })
        .collect()
}

/// The MCP tool definitions as Anthropic Messages tools.
pub fn anthropic_tools(defs: &[Value]) -> Vec<Value> {
    defs.iter()
        .filter_map(|d| {
            let name = d.get("name")?.as_str()?;
            Some(json!({
                "name": name,
                "description": d.get("description").and_then(Value::as_str).unwrap_or(""),
                "input_schema": d.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            }))
        })
        .collect()
}

/// One tool result from an MCP [`figcraft_mcp::ToolResult`]: its text and any images.
pub fn tool_output(result: &figcraft_mcp::ToolResult) -> (String, Vec<Image>) {
    let mut text = String::new();
    let mut images = Vec::new();
    for c in &result.content {
        match c.get("type").and_then(Value::as_str) {
            Some("text") => {
                let t = c.get("text").and_then(Value::as_str).unwrap_or("");
                if !text.is_empty() && !t.is_empty() {
                    text.push('\n');
                }
                text.push_str(t);
            }
            Some("image") => {
                let mime = c.get("mimeType").and_then(Value::as_str).unwrap_or("image/png");
                if let Some(data) = c.get("data").and_then(Value::as_str) {
                    images.push(Image { mime: mime.to_string(), data: data.to_string() });
                }
            }
            _ => {}
        }
    }
    (text, images)
}

/// Cut a tool's text to a size a model can take, keeping both ends: the start names what ran and
/// the end holds the error or the summary.
pub fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let keep = max.saturating_div(2);
    let mut start = keep;
    while start > 0 && !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = text.len() - keep;
    while end < text.len() && !text.is_char_boundary(end) {
        end += 1;
    }
    format!("{}\n…[{} bytes left out]…\n{}", &text[..start], end - start, &text[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_keep_their_schema_in_both_dialects() {
        let defs = vec![json!({
            "name": "create_node",
            "description": "Create a layer",
            "inputSchema": {"type": "object", "properties": {"type": {"type": "string"}}}
        })];
        let o = openai_tools(&defs);
        assert_eq!(o[0]["function"]["name"], "create_node");
        assert_eq!(o[0]["function"]["parameters"]["properties"]["type"]["type"], "string");
        let a = anthropic_tools(&defs);
        assert_eq!(a[0]["name"], "create_node");
        assert_eq!(a[0]["input_schema"]["type"], "object");
    }

    #[test]
    fn tool_output_separates_text_and_images() {
        let r = figcraft_mcp::ToolResult {
            content: vec![
                json!({"type": "text", "text": "hello"}),
                json!({"type": "image", "mimeType": "image/png", "data": "AAAA"}),
                json!({"type": "text", "text": "world"}),
            ],
            is_error: false,
        };
        let (text, images) = tool_output(&r);
        assert_eq!(text, "hello\nworld");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].mime, "image/png");
    }

    #[test]
    fn clipping_keeps_both_ends_and_stays_on_char_boundaries() {
        let s = format!("start{}end", "é".repeat(100));
        let out = clip(&s, 40);
        assert!(out.starts_with("start"));
        assert!(out.ends_with("end"));
        assert!(out.len() < s.len());
    }
}
