//! Blocking HTTP for the provider adapters: rustls, no async runtime (the shape `figcraft-mcp`
//! and `collab-net` already use).

use std::io::{BufRead, BufReader};
use std::time::Duration;

use serde_json::Value;

pub struct Http {
    agent: ureq::Agent,
}

/// A response whose body is still being read (the SSE stream of a model answer).
pub struct Reply {
    pub status: u16,
    pub body: Box<dyn BufRead + Send>,
}

impl Http {
    pub fn new() -> Self {
        // A streamed answer can run for minutes: no whole-request deadline, but a stuck
        // connection is caught by the per-read limit.
        Self::build(None)
    }

    /// For a short question (the model list): the whole request ends within `deadline`.
    pub fn with_deadline(deadline: Duration) -> Self {
        Self::build(Some(deadline))
    }

    fn build(deadline: Option<Duration>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(deadline)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .timeout_per_read(Some(Duration::from_secs(300)))
            // A 4xx carries the provider's message: read it, don't turn it into a bare error.
            .http_status_as_error(false)
            .build();
        Self { agent: config.new_agent() }
    }

    fn send(&self, request: ureq::RequestBuilder<ureq::typestate::WithBody>, headers: &[(&str, String)], body: &Value) -> Result<Reply, String> {
        let mut request = request;
        for (name, value) in headers {
            request = request.header(*name, value.clone());
        }
        let response = request.send_json(body).map_err(network)?;
        let status = response.status().as_u16();
        let body = Box::new(BufReader::new(response.into_body().into_reader()));
        Ok(Reply { status, body })
    }

    /// POST JSON and stream the answer back.
    pub fn post(&self, url: &str, headers: &[(&str, String)], body: &Value) -> Result<Reply, String> {
        self.send(self.agent.post(url), headers, body)
    }

    /// GET JSON (model lists), with the response body read whole.
    pub fn get_json(&self, url: &str, headers: &[(&str, String)]) -> Result<Value, String> {
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.header(*name, value.clone());
        }
        let response = request.call().map_err(network)?;
        let status = response.status().as_u16();
        let mut body = response.into_body();
        let text = body.read_to_string().map_err(|e| format!("reading the answer failed: {e}"))?;
        if status >= 400 {
            return Err(status_message(status, &text));
        }
        serde_json::from_str(&text).map_err(|e| format!("the endpoint sent something that is not JSON: {e}"))
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

fn network(e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(t) => format!("the endpoint did not answer in time ({t})"),
        ureq::Error::StatusCode(code) => format!("the endpoint answered {code}"),
        ureq::Error::Io(e) => format!("network error: {e}"),
        other => format!("request failed: {other}"),
    }
}

/// The provider's own error message when it sent one, else the status and the start of the body.
pub fn status_message(status: u16, body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body)
        && let Some(m) = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str)
    {
        return format!("{status}: {m}");
    }
    let head: String = body.chars().take(400).collect();
    format!("{status}: {}", head.trim())
}

/// The whole body of a failed reply, for its message.
pub fn read_error(status: u16, body: Box<dyn BufRead + Send>) -> String {
    use std::io::Read as _;
    let mut text = String::new();
    let _ = body.take(64 * 1024).read_to_string(&mut text);
    status_message(status, &text)
}
