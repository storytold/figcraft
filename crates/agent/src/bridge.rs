//! The bridge to the open window.
//!
//! The agent runs on its own thread and must not touch the session (it lives on the UI thread).
//! Every tool call becomes a [`Call`] the UI drains into its control queue, exactly like a request
//! from `figcraft-cli mcp --attach`; the reply comes back on the call's channel. Implementing
//! [`figcraft_mcp::Backend`] over that channel is what lets the agent reuse the MCP tool set
//! unchanged, with the same behaviour an external MCP client gets.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

/// What a request the window no longer runs answers.
pub const NOT_WANTED: &str = "Not run: the user stopped the agent, or its turn ended";

/// One control request from the agent thread to the UI thread.
pub struct Call {
    pub method: String,
    pub params: Value,
    pub reply: Sender<Result<Value, String>>,
    /// Whether the command-line agent's call this belongs to is still wanted ([`Remote::gated`]):
    /// the window runs nothing once it says no (Stop, the turn's end).
    pub wanted: Option<craft_agent::Wanted>,
}

/// The UI side: the calls the agent thread is waiting for.
pub struct Bridge {
    pub calls: Receiver<Call>,
}

/// The agent side: sends calls and waits for their answers.
#[derive(Clone)]
pub struct Remote {
    tx: Sender<Call>,
    /// The name every command runs as, so the app shows the agent's avatar and signs its comments.
    agent: String,
    /// Wakes the window, which is idle between frames while the agent waits for an answer.
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The tool call running now, for a remote made with [`Remote::gated`].
    wanted: Arc<Mutex<Option<craft_agent::Wanted>>>,
}

/// A fresh pair: the UI keeps the bridge, the agent thread keeps the remote.
pub fn pair(agent: impl Into<String>, wake: Arc<dyn Fn() + Send + Sync>) -> (Bridge, Remote) {
    let (tx, rx) = channel();
    (Bridge { calls: rx }, Remote { tx, agent: agent.into(), wake, wanted: Arc::default() })
}

impl Remote {
    /// How long one tool call waits for the UI before giving up.
    const WAIT: Duration = Duration::from_secs(600);

    /// This remote with a tool call slot of its own ([`Self::set_wanted`]); its clones share it.
    pub fn gated(&self) -> Self {
        Self { wanted: Arc::default(), ..self.clone() }
    }

    /// The tool call the next requests belong to, until it is cleared with `None`.
    pub fn set_wanted(&self, wanted: Option<craft_agent::Wanted>) {
        *self.wanted.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = wanted;
    }

    /// Send one control method and wait for its answer.
    pub fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        self.send(method, params)
    }

    fn send(&self, method: &str, mut params: Value) -> Result<Value, String> {
        if method == "engine.execute" {
            // The app shows an AI agent's presence from this, and signs its comments.
            params["agent"] = json!(self.agent);
        }
        let wanted = self.wanted.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if wanted.as_ref().is_some_and(|w| !w()) {
            return Err(NOT_WANTED.to_string());
        }
        let (reply, answer) = channel();
        self.tx.send(Call { method: method.to_string(), params, reply, wanted }).map_err(|_| "the window closed".to_string())?;
        (self.wake)();
        match answer.recv_timeout(Self::WAIT) {
            Ok(r) => r,
            Err(_) => Err(format!("the window did not answer `{method}` in time")),
        }
    }
}

impl figcraft_mcp::Backend for Remote {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.send(method, params)
    }

    fn has_ui(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        "the open window".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_carries_the_agent_name_and_its_reply() {
        let (bridge, mut remote) = pair("FigCraft Agent", Arc::new(|| {}));
        let t = std::thread::spawn(move || figcraft_mcp::Backend::call(&mut remote, "engine.execute", json!({"command": "frame.create"})));
        let call = bridge.calls.recv().expect("a call");
        assert_eq!(call.method, "engine.execute");
        assert_eq!(call.params["agent"], "FigCraft Agent");
        call.reply.send(Ok(json!({"id": 7}))).expect("reply");
        assert_eq!(t.join().expect("thread"), Ok(json!({"id": 7})));
    }

    #[test]
    fn a_closed_window_fails_the_call_instead_of_hanging() {
        let (bridge, remote) = pair("Agent", Arc::new(|| {}));
        drop(bridge);
        let mut remote = remote;
        let err = figcraft_mcp::Backend::call(&mut remote, "document.inspect", json!({})).unwrap_err();
        assert!(err.contains("window closed"));
    }
}
