//! The Anthropic Messages dialect.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::config::Provider;
use crate::http::{Http, read_error};
use crate::neutral::{Block, Message, Role};
use crate::{Invocation, Step};

const ANTHROPIC_VERSION: &str = "2023-06-01";

pub fn payload(provider: &Provider, system: &str, messages: &[Message], tools: &[Value]) -> Value {
    let mut body = json!({
        "model": provider.model,
        "max_tokens": provider.max_tokens.max(1),
        "system": system,
        "messages": wire_messages(messages),
        "stream": true,
    });
    let tools = crate::neutral::anthropic_tools(tools);
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    body
}

fn wire_messages(messages: &[Message]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for m in messages {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
        };
        let mut content = Vec::new();
        for b in &m.blocks {
            match b {
                Block::Text(t) | Block::Context(t) => content.push(json!({"type": "text", "text": t})),
                Block::Image(i) => content.push(json!({
                    "type": "image",
                    "source": {"type": "base64", "media_type": i.mime, "data": i.data},
                })),
                Block::ToolCall { id, name, args, .. } => content.push(json!({
                    "type": "tool_use",
                    "id": id,
                    "name": name,
                    "input": args,
                })),
                Block::ToolResult { id, ok, text, images, .. } => {
                    let mut blocks = vec![json!({"type": "text", "text": text})];
                    for i in images {
                        blocks.push(json!({
                            "type": "image",
                            "source": {"type": "base64", "media_type": i.mime, "data": i.data},
                        }));
                    }
                    content.push(json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": blocks,
                        "is_error": !ok,
                    }));
                }
            }
        }
        if content.is_empty() {
            continue;
        }
        // Anthropic wants alternating roles; two user messages in a row (text, then tool results)
        // are merged into one.
        if let Some(last) = out.last_mut()
            && last["role"].as_str() == Some(role)
            && let Some(parts) = last["content"].as_array_mut()
        {
            parts.extend(content);
            continue;
        }
        out.push(json!({"role": role, "content": content}));
    }
    out
}

fn headers(provider: &Provider, session: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![
        ("x-api-key", provider.api_key.trim().to_string()),
        ("anthropic-version", ANTHROPIC_VERSION.to_string()),
        ("accept", "text/event-stream".to_string()),
    ];
    if provider.base_url.contains("opencode.ai") {
        h.push(("x-opencode-session", session.to_string()));
    }
    h
}

pub fn stream(
    http: &Http,
    provider: &Provider,
    system: &str,
    messages: &[Message],
    tools: &[Value],
    session: &str,
    on_text: &mut dyn FnMut(&str),
    cancel: &AtomicBool,
) -> Result<Step, String> {
    let reply = http.post(&provider.endpoint(), &headers(provider, session), &payload(provider, system, messages, tools))?;
    if reply.status >= 400 {
        return Err(read_error(reply.status, reply.body));
    }
    let events = crate::sse::spawn_events(reply.body);
    let mut step = Step::default();
    let mut pending: BTreeMap<u64, Pending> = BTreeMap::new();
    // `message_stop` ends a whole answer; a stream that ends before it was cut off.
    let mut stopped = false;
    while let Some(event) = crate::sse::next(&events, cancel)? {
        if event.data.trim().is_empty() {
            continue;
        }
        let v: Value = match serde_json::from_str(&event.data) {
            Ok(v) => v,
            Err(e) => {
                log::debug!("skipping a stream event that is not JSON: {e}");
                continue;
            }
        };
        match event.name.as_str() {
            "message_stop" => {
                stopped = true;
                break;
            }
            "message_start" => {
                if let Some(u) = v.get("message").and_then(|m| m.get("usage")) {
                    step.usage.input = u.get("input_tokens").and_then(Value::as_u64).unwrap_or(step.usage.input);
                    step.usage.output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(step.usage.output);
                }
            }
            "content_block_start" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let block = &v["content_block"];
                match block.get("type").and_then(Value::as_str) {
                    Some("tool_use") => {
                        let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                        let name = block.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        // The start carries `input: {}` as a placeholder before the streamed
                        // fragments; it is the input only when no fragment follows.
                        let initial = block.get("input").filter(|i| !i.is_null()).map(|i| i.to_string()).unwrap_or_default();
                        pending.insert(index, Pending { id, name, initial, streamed: String::new() });
                    }
                    Some("text") => {
                        if let Some(t) = block.get("text").and_then(Value::as_str)
                            && !t.is_empty()
                        {
                            step.text.push_str(t);
                            on_text(t);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_delta" => {
                let index = v.get("index").and_then(Value::as_u64).unwrap_or(0);
                let delta = &v["delta"];
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(t) = delta.get("text").and_then(Value::as_str) {
                            step.text.push_str(t);
                            on_text(t);
                        }
                    }
                    Some("input_json_delta") => {
                        if let Some(partial) = delta.get("partial_json").and_then(Value::as_str)
                            && let Some(entry) = pending.get_mut(&index)
                        {
                            entry.streamed.push_str(partial);
                        }
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(reason) = v.get("delta").and_then(|d| d.get("stop_reason")).and_then(Value::as_str) {
                    step.stop = reason.to_string();
                }
                if let Some(u) = v.get("usage") {
                    step.usage.output = u.get("output_tokens").and_then(Value::as_u64).unwrap_or(step.usage.output);
                }
            }
            "error" => {
                let msg =
                    v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| event.data.clone());
                return Err(msg);
            }
            _ => {}
        }
    }
    if !stopped {
        return Err(crate::openai::INTERRUPTED.to_string());
    }
    for (i, p) in pending {
        if let Some(call) = p.into_call(i) {
            step.calls.push(call);
        }
    }
    Ok(step)
}

/// A tool call being built: the input its start gave, and the fragments streamed after it.
struct Pending {
    id: String,
    name: String,
    initial: String,
    streamed: String,
}

impl Pending {
    fn into_call(self, index: u64) -> Option<Invocation> {
        if self.name.is_empty() {
            return None;
        }
        let id = if self.id.is_empty() { format!("toolu_{index}") } else { self.id };
        let raw = if self.streamed.trim().is_empty() { self.initial } else { self.streamed };
        let args = if raw.trim().is_empty() {
            json!({})
        } else {
            match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(e) => {
                    log::warn!("tool call {} sent arguments that are not JSON: {e}", self.name);
                    Value::Null
                }
            }
        };
        Some(Invocation { id, name: self.name, args, args_raw: raw, signature: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ApiKind;

    fn provider() -> Provider {
        let mut p = Provider::new("Anthropic", ApiKind::AnthropicMessages, "https://api.anthropic.com/v1");
        p.model = "claude-sonnet-5".into();
        p.api_key = "sk-ant".into();
        p.max_tokens = 4096;
        p
    }

    #[test]
    fn the_system_prompt_is_top_level_and_max_tokens_is_sent() {
        let messages = vec![Message::user_text("hi")];
        let body = payload(&provider(), "you design", &messages, &[]);
        assert_eq!(body["system"], "you design");
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["messages"][0]["content"][0]["text"], "hi");
    }

    #[test]
    fn tool_results_are_user_blocks_with_images_inside() {
        let messages = vec![Message {
            role: Role::User,
            blocks: vec![Block::ToolResult {
                id: "toolu_1".into(),
                name: "screenshot".into(),
                ok: true,
                text: "the page".into(),
                images: vec![crate::neutral::Image { mime: "image/png".into(), data: "AAAA".into() }],
            }],
        }];
        let body = payload(&provider(), "s", &messages, &[]);
        let block = &body["messages"][0]["content"][0];
        assert_eq!(block["type"], "tool_result");
        assert_eq!(block["content"][1]["type"], "image");
        assert_eq!(block["content"][1]["source"]["data"], "AAAA");
    }

    #[test]
    fn consecutive_user_messages_are_merged() {
        let messages = vec![Message::user_text("look"), Message::user_text("again")];
        let body = payload(&provider(), "s", &messages, &[]);
        let wire = body["messages"].as_array().cloned().unwrap_or_default();
        assert_eq!(wire.len(), 1, "Anthropic requires alternating roles");
        assert_eq!(wire[0]["content"].as_array().map(Vec::len), Some(2));
    }

    fn call(initial: &str, fragments: &[&str]) -> Option<Invocation> {
        let streamed = fragments.concat();
        Pending { id: "toolu_1".into(), name: "load_skill".into(), initial: initial.into(), streamed }.into_call(0)
    }

    #[test]
    fn streamed_arguments_replace_the_placeholder_input() {
        let c = call("{}", &["{\"name\":", "\"Design review\"}"]).expect("a call");
        assert_eq!(c.args["name"], "Design review");
        let none = call("{}", &[]).expect("a call");
        assert_eq!(none.args, json!({}), "no fragments: the start's input is the input");
    }

    #[test]
    fn headers_use_x_api_key_not_bearer() {
        let h = headers(&provider(), "s");
        assert!(h.iter().any(|(k, v)| *k == "x-api-key" && v == "sk-ant"));
        assert!(h.iter().any(|(k, _)| *k == "anthropic-version"));
        assert!(!h.iter().any(|(k, _)| *k == "authorization"));
    }
}
