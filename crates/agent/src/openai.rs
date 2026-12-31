//! The OpenAI Chat Completions dialect: most gateways speak it (OpenAI, OpenCode Zen/Go,
//! OpenRouter, DeepSeek, Ollama, LM Studio and custom endpoints).

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};

use crate::config::Provider;
use crate::http::{Http, read_error};
use crate::neutral::{Block, Message, Role};
use crate::{Invocation, Step, Usage};

/// What a stream that ended before the answer did is reported as.
pub const INTERRUPTED: &str = "the connection closed before the answer finished; ask the agent to continue";

/// The request body for one step of the conversation.
pub fn payload(provider: &Provider, system: &str, messages: &[Message], tools: &[Value]) -> Value {
    let mut body = json!({
        "model": provider.model,
        "messages": wire_messages(system, messages),
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if let Some(limit) = provider.output_limit {
        body["max_tokens"] = json!(limit.max(1));
    }
    let tools = crate::neutral::openai_tools(tools);
    let effort = provider.effective_reasoning(&provider.model).and_then(|r| {
        r.effort().or_else(|| {
            // Direct DeepSeek models default to thinking enabled when `reasoning_effort` is
            // omitted, and return 400 on subsequent tool turns unless streamed `reasoning_content`
            // is replayed; until the adapter preserves `reasoning_content`, tool-bearing `Auto`
            // requests disable thinking with `"none"`.
            (r == crate::config::Reasoning::Auto && !tools.is_empty() && provider.is_direct_deepseek()).then_some("none")
        })
    });
    if let Some(effort) = effort {
        body["reasoning_effort"] = json!(effort);
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
        body["tool_choice"] = json!("auto");
    }
    body
}

fn wire_messages(system: &str, messages: &[Message]) -> Vec<Value> {
    let mut out = vec![json!({"role": "system", "content": system})];
    for m in messages {
        match m.role {
            Role::Assistant => {
                let mut text = String::new();
                let mut calls = Vec::new();
                for b in &m.blocks {
                    match b {
                        Block::Text(t) => text.push_str(t),
                        Block::ToolCall { id, name, args } => calls.push(json!({
                            "id": id,
                            "type": "function",
                            "function": {"name": name, "arguments": serde_json::to_string(args).unwrap_or_else(|_| "{}".into())},
                        })),
                        _ => {}
                    }
                }
                let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
                if !calls.is_empty() {
                    msg["tool_calls"] = json!(calls);
                }
                out.push(msg);
            }
            Role::User => {
                let mut content = Vec::new();
                // Images from tool results cannot ride in the `tool` role's text, so they follow
                // in a user message (every compatible endpoint accepts that).
                let mut tool_images = Vec::new();
                for b in &m.blocks {
                    match b {
                        Block::Text(t) | Block::Context(t) => content.push(json!({"type": "text", "text": t})),
                        Block::Image(i) => content.push(json!({"type": "image_url", "image_url": {"url": data_url(i)}})),
                        Block::ToolResult { id, text, images, .. } => {
                            out.push(json!({"role": "tool", "tool_call_id": id, "content": text}));
                            tool_images.extend(images.iter().map(data_url));
                        }
                        Block::ToolCall { .. } => {}
                    }
                }
                if !content.is_empty() {
                    out.push(json!({"role": "user", "content": content}));
                }
                if !tool_images.is_empty() {
                    let mut parts = vec![json!({"type": "text", "text": "Images from the tool results above:"})];
                    for url in tool_images {
                        parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                    }
                    out.push(json!({"role": "user", "content": parts}));
                }
            }
        }
    }
    out
}

fn data_url(image: &crate::neutral::Image) -> String {
    format!("data:{};base64,{}", image.mime, image.data)
}

fn headers(provider: &Provider, session: &str) -> Vec<(&'static str, String)> {
    let mut h = vec![("authorization", format!("Bearer {}", provider.api_key.trim())), ("accept", "text/event-stream".to_string())];
    // OpenCode Zen/Go asks for one stable id per conversation, to route it to the same upstream
    // and keep its prompt cache warm.
    if provider.base_url.contains("opencode.ai") {
        h.push(("x-opencode-session", session.to_string()));
    }
    h
}

/// Send the conversation and read the streamed answer into a [`Step`].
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
    let headers = headers(provider, session);
    let mut body = payload(provider, system, messages, tools);
    let mut reply = http.post(&provider.endpoint(), &headers, &body)?;
    if reply.status >= 400 {
        let error = read_error(reply.status, reply.body);
        // Some reasoning models (OpenAI's GPT-6 family) take function tools on Chat Completions
        // only with reasoning switched off, whatever effort was chosen or left to the default:
        // ask once more the way the endpoint says it accepts.
        if !wants_no_reasoning(&body, &error) {
            return Err(error);
        }
        log::info!("{}: the model takes tools only without reasoning; asking again with reasoning_effort \"none\"", provider.model);
        body["reasoning_effort"] = json!("none");
        reply = http.post(&provider.endpoint(), &headers, &body)?;
        if reply.status >= 400 {
            return Err(read_error(reply.status, reply.body));
        }
    }
    let events = crate::sse::spawn_events(reply.body);
    let mut step = Step::default();
    // Whether the endpoint said the answer is over (`finish_reason` or `[DONE]`); a stream that
    // just ends without it was cut off.
    let mut finished = false;
    // Tool calls arrive split across chunks: keyed by their `index`, their name once, their
    // arguments as JSON text joined together.
    let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
    while let Some(event) = crate::sse::next(&events, cancel)? {
        let data = event.data.trim();
        if data.is_empty() {
            continue;
        }
        if data == "[DONE]" {
            finished = true;
            break;
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            // An endpoint may send a keep-alive payload that is not JSON.
            Err(_) => continue,
        };
        if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
            let msg = err.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| err.to_string());
            return Err(msg);
        }
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            step.usage = Usage {
                input: u.get("prompt_tokens").and_then(Value::as_u64).unwrap_or(step.usage.input),
                output: u.get("completion_tokens").and_then(Value::as_u64).unwrap_or(step.usage.output),
            };
        }
        let Some(choice) = v.get("choices").and_then(|c| c.get(0)) else { continue };
        if let Some(delta) = choice.get("delta") {
            match delta.get("content") {
                Some(Value::String(t)) => {
                    step.text.push_str(t);
                    on_text(t);
                }
                Some(Value::Array(parts)) => {
                    for part in parts {
                        if part.get("type").and_then(Value::as_str) == Some("text")
                            && let Some(t) = part.get("text").and_then(Value::as_str)
                        {
                            step.text.push_str(t);
                            on_text(t);
                        }
                    }
                }
                _ => {}
            }
            if let Some(list) = delta.get("tool_calls").and_then(Value::as_array) {
                for tc in list {
                    let index = tc.get("index").and_then(Value::as_u64).unwrap_or(0);
                    let entry = calls.entry(index).or_default();
                    if let Some(id) = tc.get("id").and_then(Value::as_str) {
                        entry.0 = id.to_string();
                    }
                    if let Some(name) = tc.get("function").and_then(|f| f.get("name")).and_then(Value::as_str) {
                        entry.1.push_str(name);
                    }
                    if let Some(args) = tc.get("function").and_then(|f| f.get("arguments")).and_then(Value::as_str) {
                        entry.2.push_str(args);
                    }
                }
            }
        }
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            step.stop = reason.to_string();
            finished = true;
        }
    }
    if !finished {
        return Err(INTERRUPTED.to_string());
    }
    for (i, (id, name, raw)) in calls {
        if name.is_empty() {
            continue;
        }
        let id = if id.is_empty() { format!("call_{i}") } else { id };
        step.calls.push(Invocation { id, name, args: parse_args(&raw), args_raw: raw });
    }
    Ok(step)
}

/// Whether a failed request carried tools and the endpoint answered that tools need
/// `reasoning_effort` set to `"none"` (and the request did not already say so).
fn wants_no_reasoning(body: &Value, error: &str) -> bool {
    if body.get("tools").is_none() || body.get("reasoning_effort").and_then(Value::as_str) == Some("none") {
        return false;
    }
    let e = error.to_ascii_lowercase();
    e.starts_with("400") && e.contains("reasoning_effort") && e.contains("'none'")
}

fn parse_args(raw: &str) -> Value {
    if raw.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(raw).unwrap_or_else(|e| {
        log::warn!("tool call arguments are not JSON: {e}");
        Value::Null
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ApiKind;

    fn provider() -> Provider {
        let mut p = Provider::new("Go", ApiKind::OpenAiCompletions, "https://opencode.ai/zen/go/v1");
        p.model = "deepseek-v4.1-flash".into();
        p.api_key = "sk-test".into();
        p
    }

    #[test]
    fn tool_calls_and_tool_results_use_the_compatible_shape() {
        let mut messages = vec![Message::user_text("hi")];
        messages.push(Message {
            role: Role::Assistant,
            blocks: vec![
                Block::Text("looking".into()),
                Block::ToolCall { id: "call_1".into(), name: "run_command".into(), args: json!({"command": "frame.create"}) },
            ],
        });
        messages.push(Message {
            role: Role::User,
            blocks: vec![Block::ToolResult { id: "call_1".into(), name: "run_command".into(), ok: true, text: "{\"id\":3}".into(), images: vec![] }],
        });
        let body = payload(&provider(), "system", &messages, &[]);
        let wire = body["messages"].as_array().cloned().unwrap_or_default();
        assert_eq!(wire[0]["role"], "system");
        assert_eq!(wire[1]["content"][0]["text"], "hi");
        assert_eq!(wire[2]["tool_calls"][0]["function"]["name"], "run_command");
        assert_eq!(wire[3]["role"], "tool");
        assert_eq!(wire[3]["tool_call_id"], "call_1");
    }

    #[test]
    fn an_image_comes_back_as_a_data_url_on_the_user_message() {
        let messages = vec![Message {
            role: Role::User,
            blocks: vec![Block::Text("what is this".into()), Block::Image(crate::neutral::Image { mime: "image/png".into(), data: "AAAA".into() })],
        }];
        let body = payload(&provider(), "s", &messages, &[]);
        let parts = body["messages"][1]["content"].as_array().cloned().unwrap_or_default();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,AAAA");
    }

    #[test]
    fn reasoning_effort_is_sent_only_when_chosen() {
        use crate::config::Reasoning;
        let mut p = provider();
        let messages = vec![Message::user_text("hi")];
        let cases = [
            ("deepseek-v4.1-flash", Reasoning::Auto, None),
            ("deepseek-v4.1-flash", Reasoning::High, Some("high")),
            ("gpt-4.1", Reasoning::High, None),
            ("gpt-6.1-sol", Reasoning::High, Some("high")),
            ("gpt-6.1-sol", Reasoning::Off, None),
            ("gpt-6.2-astra", Reasoning::Off, None),
            ("gpt-6.2-astra", Reasoning::High, Some("high")),
            ("gpt-6-sol", Reasoning::Off, Some("none")),
            ("deepseek-flash", Reasoning::High, Some("high")),
            ("deepseek-flash", Reasoning::Medium, None),
            ("deepseek-flash", Reasoning::Off, Some("none")),
            ("gpt-oss:20b", Reasoning::Off, None),
            ("gpt-oss:20b", Reasoning::High, Some("high")),
            ("gpt-5.4-pro", Reasoning::Low, None),
            ("gpt-5.4-pro", Reasoning::Off, None),
            ("gpt-5.4-pro", Reasoning::Medium, Some("medium")),
            ("gpt-5.4-pro", Reasoning::High, Some("high")),
            ("gpt-5.5-pro", Reasoning::Low, None),
            ("gpt-5.5-pro", Reasoning::Off, None),
            ("gpt-5.5-pro", Reasoning::Medium, Some("medium")),
            ("gpt-5.5-pro", Reasoning::High, Some("high")),
            ("gemini-3-pro", Reasoning::Off, None),
            ("gemini-2.5-pro", Reasoning::Off, None),
            ("gemini-2.5-flash", Reasoning::Off, Some("none")),
            ("anthropic/claude-sonnet-5.6", Reasoning::High, Some("high")),
            ("anthropic/claude-sonnet-5.6", Reasoning::Off, None),
            ("anthropic/claude-sonnet-4.6", Reasoning::Off, Some("none")),
            ("qwen/qwen3-coder", Reasoning::High, None),
        ];
        for (model, reasoning, expected) in cases {
            p.model = model.into();
            p.reasoning = reasoning;
            let body = payload(&p, "s", &messages, &[]);
            assert_eq!(body.get("reasoning_effort").and_then(Value::as_str), expected, "{model} with {reasoning:?}");
        }
        p.model_efforts.insert("deepseek/deepseek-v4.1-flash".into(), vec![Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]);
        p.model = "deepseek/deepseek-v4.1-flash".into();
        p.reasoning = Reasoning::Medium;
        assert!(payload(&p, "s", &messages, &[]).get("reasoning_effort").is_none(), "catalog subset must omit unsupported Medium");
        p.reasoning = Reasoning::Low;
        assert_eq!(payload(&p, "s", &messages, &[])["reasoning_effort"], "low");
    }

    fn tool() -> Vec<Value> {
        vec![json!({"name": "run_command", "description": "d", "inputSchema": {"type": "object"}})]
    }

    #[test]
    fn reasoning_can_be_switched_off() {
        use crate::config::Reasoning;
        let mut p = provider();
        p.reasoning = Reasoning::Off;
        let body = payload(&p, "s", &[Message::user_text("hi")], &tool());
        assert_eq!(body["reasoning_effort"], "none");
        assert_eq!(body["tools"][0]["function"]["name"], "run_command");
    }

    #[test]
    fn direct_openai_tool_requests_honor_none_only_and_responses_only_models() {
        use crate::config::{PRESETS, Reasoning};
        let preset = PRESETS.iter().find(|p| p.name == "OpenAI");
        assert!(preset.is_some(), "OpenAI preset missing");
        let Some(preset) = preset else { return };
        let mut p = Provider::from_preset(preset);
        let messages = vec![Message::user_text("hi")];
        let tools = tool();
        for model in ["gpt-5.4", "gpt-5.4-mini", "gpt-5.5", "gpt-6-sol", "gpt-6-luna"] {
            p.model = model.into();
            let choices = p.model_thinking_choices(model).to_vec();
            assert_eq!(choices, Reasoning::CHOICES_OFF_ONLY, "{model}");
            for choice in choices {
                p.reasoning = choice;
                let effort = payload(&p, "s", &messages, &tools).get("reasoning_effort").and_then(Value::as_str).map(str::to_string);
                assert!(matches!(effort.as_deref(), None | Some("none")), "{model} {choice:?} sent {effort:?}");
            }
            for stale in [Reasoning::Low, Reasoning::Medium, Reasoning::High] {
                p.reasoning = stale;
                assert!(
                    payload(&p, "s", &messages, &tools).get("reasoning_effort").is_none(),
                    "{model} with stale {stale:?} must omit reasoning_effort on direct OpenAI"
                );
            }
        }
        for model in [
            "gpt-6.1-terra",
            "gpt-6.1-sol",
            "gpt-6.2-sol",
            "gpt-6-astra",
            "gpt-6.2-astra",
            "gpt-6.3-astra",
            "gpt-5-pro",
            "gpt-5.4-pro",
            "gpt-5.3-codex",
            "o3-pro",
        ] {
            p.model = model.into();
            assert!(p.model_thinking_choices(model).is_empty(), "{model}");
            for reasoning in Reasoning::CHOICES {
                p.reasoning = *reasoning;
                assert!(
                    payload(&p, "s", &messages, &tools).get("reasoning_effort").is_none(),
                    "{model} with {reasoning:?} must omit reasoning_effort on direct OpenAI"
                );
            }
        }
        p.model = "gpt-5.2".into();
        p.reasoning = Reasoning::High;
        assert_eq!(payload(&p, "s", &messages, &tools).get("reasoning_effort").and_then(Value::as_str), Some("high"));
        p.model = "gpt-5-mini".into();
        assert_eq!(payload(&p, "s", &messages, &tools).get("reasoning_effort").and_then(Value::as_str), Some("high"));
        p.reasoning = Reasoning::Off;
        assert!(payload(&p, "s", &messages, &tools).get("reasoning_effort").is_none(), "gpt-5-mini must omit unsupported none");
    }

    #[test]
    fn direct_deepseek_tool_requests_never_send_thinking_efforts() {
        use crate::config::Reasoning;
        let messages = vec![Message::user_text("hi")];
        let tools = tool();
        let mut static_p = Provider::new("DeepSeek", ApiKind::OpenAiCompletions, "https://api.deepseek.com/v1");
        let mut catalog_p = static_p.clone();
        for model in ["deepseek-flash", "deepseek-v4-pro", "deepseek-v3.2"] {
            catalog_p.model_efforts.insert(model.into(), vec![Reasoning::Auto, Reasoning::Off, Reasoning::Low, Reasoning::High]);
        }
        for model in ["deepseek-reasoner", "deepseek-r1"] {
            catalog_p.model_efforts.insert(model.into(), vec![Reasoning::Auto, Reasoning::Low, Reasoning::High]);
        }
        for p in [&mut static_p, &mut catalog_p] {
            for model in ["deepseek-flash", "deepseek-v4-pro", "deepseek-v3.2"] {
                p.model = model.into();
                for level in Reasoning::CHOICES {
                    p.reasoning = *level;
                    assert_eq!(
                        payload(p, "s", &messages, &tools).get("reasoning_effort").and_then(Value::as_str),
                        Some("none"),
                        "{model} {level:?} with tools must send none"
                    );
                }
            }
            p.model = "deepseek-flash".into();
            p.reasoning = Reasoning::Auto;
            assert!(payload(p, "s", &messages, &[]).get("reasoning_effort").is_none(), "tool-less Auto omits reasoning_effort");
            p.reasoning = Reasoning::Off;
            assert_eq!(payload(p, "s", &messages, &[]).get("reasoning_effort").and_then(Value::as_str), Some("none"));
            for model in ["deepseek-reasoner", "deepseek-r1", "deepseek-chat"] {
                p.model = model.into();
                for req_tools in [tools.as_slice(), &[]] {
                    for level in Reasoning::CHOICES {
                        p.reasoning = *level;
                        assert!(
                            payload(p, "s", &messages, req_tools).get("reasoning_effort").is_none(),
                            "{model} {level:?} must omit reasoning_effort"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_model_that_takes_tools_only_without_reasoning_is_asked_again_without_it() {
        use crate::config::Reasoning;
        let error = "400: Function tools with reasoning_effort are not supported for gpt-6.1-terra in /v1/chat/completions. \
                     To use function tools, use /v1/responses or set reasoning_effort to 'none'.";
        let messages = vec![Message::user_text("hi")];
        let mut p = provider();
        // Auto (the field left out) and a chosen effort are both asked again.
        assert!(wants_no_reasoning(&payload(&p, "s", &messages, &tool()), error));
        p.reasoning = Reasoning::High;
        assert!(wants_no_reasoning(&payload(&p, "s", &messages, &tool()), error));
        // Not once "none" was sent, not without tools, and not for other errors.
        p.reasoning = Reasoning::Off;
        assert!(!wants_no_reasoning(&payload(&p, "s", &messages, &tool()), error));
        p.reasoning = Reasoning::Auto;
        assert!(!wants_no_reasoning(&payload(&p, "s", &messages, &[]), error));
        assert!(!wants_no_reasoning(&payload(&p, "s", &messages, &tool()), "401: Incorrect API key provided"));
        assert!(!wants_no_reasoning(&payload(&p, "s", &messages, &tool()), "400: Unsupported parameter: 'reasoning_effort'"));
    }

    /// A stand-in endpoint that rejects tools with reasoning the way the GPT-6 models do, then
    /// answers; returns its address and the request bodies it received.
    fn tools_need_no_reasoning() -> (String, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = bodies.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        length = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut raw = vec![0; length];
                let _ = reader.read_exact(&mut raw);
                let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
                let ok = body["reasoning_effort"] == "none";
                if let Ok(mut b) = seen.lock() {
                    b.push(body);
                }
                let (status, kind, text) = if ok {
                    let chunk = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                    ("200 OK", "text/event-stream", format!("data: {chunk}\n\ndata: [DONE]\n\n"))
                } else {
                    let error = json!({"error": {"message": "Function tools with reasoning_effort are not supported for gpt-6.1-terra in /v1/chat/completions. To use function tools, use /v1/responses or set reasoning_effort to 'none'."}});
                    ("400 Bad Request", "application/json", error.to_string())
                };
                let _ =
                    write!(stream, "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}", text.len());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/v1"), bodies)
    }

    #[test]
    fn a_turn_on_a_model_that_needs_reasoning_off_for_tools_goes_through() {
        use crate::config::Reasoning;
        let (base, bodies) = tools_need_no_reasoning();
        let mut p = Provider::new("Stand-in", ApiKind::OpenAiCompletions, &base);
        p.model = "gpt-6.1-terra".into();
        p.api_key = "k".into();
        p.reasoning = Reasoning::High;
        let mut streamed = String::new();
        let step = stream(&Http::new(), &p, "s", &[Message::user_text("hi")], &tool(), "ses", &mut |t| streamed.push_str(t), &AtomicBool::new(false))
            .expect("the second request goes through");
        assert_eq!(step.text, "Done.");
        assert_eq!(streamed, "Done.");
        let bodies = bodies.lock().map(|b| b.clone()).unwrap_or_default();
        assert_eq!(bodies.len(), 2, "one rejected request, one retry");
        assert_eq!(bodies[0]["reasoning_effort"], "high");
        assert_eq!(bodies[1]["reasoning_effort"], "none");
        assert_eq!(bodies[1]["tools"], bodies[0]["tools"], "the retry keeps the tools");
        assert_eq!(bodies[1]["messages"], bodies[0]["messages"]);
        assert_eq!(bodies[1]["tools"][0]["function"]["name"], "run_command");
    }

    #[test]
    fn the_output_limit_is_sent_only_when_the_endpoint_reported_one() {
        let mut p = provider();
        let messages = vec![Message::user_text("hi")];
        assert!(payload(&p, "s", &messages, &[]).get("max_tokens").is_none(), "the stored value alone is not sent");
        // DeepSeek reports the model's output limit; the session asks for it, within its cap.
        p.base_url = "https://api.deepseek.com/v1".into();
        p.model = "deepseek-flash".into();
        p.output_limit = Some(32_768);
        assert_eq!(payload(&p, "s", &messages, &[])["max_tokens"], 32_768);
    }

    #[test]
    fn opencode_gets_a_stable_session_header() {
        let h = headers(&provider(), "abc");
        assert!(h.iter().any(|(k, v)| *k == "x-opencode-session" && v == "abc"));
        assert!(h.iter().any(|(k, v)| *k == "authorization" && v == "Bearer sk-test"));
    }

    #[test]
    fn arguments_that_do_not_parse_stay_null_for_the_loop_to_report() {
        let mut calls: BTreeMap<u64, (String, String, String)> = BTreeMap::new();
        calls.insert(0, ("id".into(), "run_command".into(), "{broken".into()));
        let (_, _, raw) = calls.remove(&0).unwrap_or_default();
        assert!(parse_args(&raw).is_null());
    }
}
