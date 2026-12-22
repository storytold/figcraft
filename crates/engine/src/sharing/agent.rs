//! Where an AI agent attached over MCP works, for the app to show like a person in a live
//! session: its name and the layers it last edited or selected, until a short while after its last
//! command ([`Session::execute_as`]). Display only: it is no undo step, it is never saved, and it is
//! not presence a live session sends (the agent shows there only if it joins one itself).
//!
//! Following the agent (`agent.follow`, its avatar's menu): after each of its commands the view
//! goes to the page of the layers it works on and, when they aren't all in view, fits them. While
//! it pauses the view stays. Following ends when its presence goes, when another file comes to the
//! front, when you move the view yourself (as with following a person) and with Escape.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use figcraft_doc::{Document, NodeId};
use serde_json::{Value, json};
use web_time::Instant;

use crate::cmd::CommandSpec;
use crate::params::boolean;
use crate::{Result, Session, ViewState, bad, changed_nodes, spec};

/// How long an agent's presence shows after its last command.
pub const LINGER: Duration = Duration::from_secs(8);
/// Most layers an agent's presence names.
pub const MAX_LAYERS: usize = 500;

/// An attached AI agent at work.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPresence {
    /// As its comments are signed ("Claude (agent)").
    pub name: String,
    /// The file it last worked in (`DocState::uid`).
    pub doc: u64,
    /// The layers its last edit changed (the innermost), or that it last selected.
    pub layers: Vec<NodeId>,
    /// The page its last command left the file on: where following finds it when it has no
    /// layers there.
    pub page: NodeId,
    /// When its last command ran.
    pub at: Instant,
}

impl AgentPresence {
    /// How much longer it shows at `now` (zero: gone).
    pub fn left(&self, now: Instant) -> Duration {
        LINGER.saturating_sub(now.saturating_duration_since(self.at))
    }
}

/// Whether the window's Agent tab has an AI model to send a request to, as the app last said
/// ([`Session::agent_model`]). Headless sessions (CLI, MCP, the browser) never have one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentModel {
    /// No model is connected.
    #[default]
    None,
    /// A model is connected and free.
    Ready,
    /// A model is connected and working on a request.
    Busy,
    /// A model is connected through a command-line agent, which runs with the tools of the
    /// person's own setup, so it is not sent a request that wants only text back.
    ToolsOnly,
}

/// Following the agent named `name` at work in file `doc`: the view the follow last left (page,
/// centre, zoom), any other view meaning the user moved it; and the count of files chosen to be in
/// front then ([`Session::document_selection_revision`]), so choosing another one ends it.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentFollow {
    name: String,
    doc: u64,
    shown: (NodeId, f64, f64, f64),
    chosen: u64,
}

/// Whether `follow` follows an agent in file `doc`.
pub(crate) fn follows_in(follow: Option<&AgentFollow>, doc: u64) -> bool {
    follow.is_some_and(|f| f.doc == doc)
}

/// Whether two view numbers are the same view.
fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

/// The document and selection a command started from: (file, document, selection, page).
pub(crate) type Before = (u64, Arc<Document>, Vec<NodeId>, NodeId);

/// The layers a command worked on, going from `before` to `after`: the innermost layers it edited
/// (a parent changes with its children's list), else the selection it changed to; `None` when it
/// did neither.
fn touched(before: &Document, after: &Document, sel_before: &[NodeId], sel_after: &[NodeId]) -> Option<Vec<NodeId>> {
    let changed: Vec<NodeId> = if std::ptr::eq(before, after) { Vec::new() } else { changed_nodes(after, before) };
    let edited: Vec<&figcraft_doc::Node> = changed.iter().filter_map(|i| after.node(*i)).filter(|n| !n.is_page()).collect();
    if !edited.is_empty() {
        let parents: HashSet<NodeId> = edited.iter().filter_map(|n| n.parent).collect();
        return Some(edited.iter().map(|n| n.id).filter(|i| !parents.contains(i)).take(MAX_LAYERS).collect());
    }
    (sel_before != sel_after).then(|| sel_after.iter().copied().take(MAX_LAYERS).collect())
}

impl Session {
    /// The document and selection before a command, for [`Session::note_agent`].
    pub(crate) fn agent_before(&self) -> Option<Before> {
        self.ds().ok().map(|d| (d.uid, d.doc.clone(), d.selection.clone(), d.page))
    }

    /// The running command is the agent's: it is at work, on what it just edited or selected
    /// (else on what it worked on before in the same file). A command that ended on another page
    /// (a batch that edits and then goes elsewhere) works where it went: only the layers it
    /// touched on that page count, and nothing from the page it left.
    /// `label`: the command's undo step's.
    pub(crate) fn note_agent(&mut self, before: Option<Before>, label: Option<&str>) {
        let (Some(name), Ok(ds)) = (self.agent.clone(), self.ds()) else { return };
        let (uid, page) = (ds.uid, ds.page);
        let before = before.filter(|b| b.0 == uid);
        let moved = before.as_ref().is_some_and(|b| b.3 != page);
        let now = before.as_ref().and_then(|(_, doc, sel, _)| touched(doc, &ds.doc, sel, &ds.selection));
        let now = if moved { Some(now.unwrap_or_default().into_iter().filter(|n| ds.doc.page_of(*n) == Some(page)).collect()) } else { now };
        let kept = self.agent_presence.take().filter(|p| p.doc == uid && p.name == name && !moved).map(|p| p.layers);
        let layers = now.or(kept).unwrap_or_default();
        self.agent_presence = Some(AgentPresence { name, doc: uid, layers, page, at: Instant::now() });
        self.agent_follow_apply(before.as_ref(), label);
    }

    /// The agent at work at `now`, if one ran a command less than [`LINGER`] before.
    pub fn agent_presence_at(&self, now: Instant) -> Option<&AgentPresence> {
        self.agent_presence.as_ref().filter(|p| !p.left(now).is_zero())
    }

    /// The agent at work at `now` in the file in front.
    fn agent_here(&self, now: Instant) -> Option<&AgentPresence> {
        let uid = self.ds().ok()?.uid;
        self.agent_presence_at(now).filter(|p| p.doc == uid)
    }

    /// Whether the view follows the agent at work.
    pub fn agent_following(&self) -> bool {
        self.agent_follow.is_some()
    }

    /// Stop following the agent (Escape, `agent.follow {on: false}`). False when the view wasn't
    /// following it.
    pub fn agent_unfollow(&mut self) -> bool {
        self.agent_follow.take().is_some()
    }

    /// The view of file `doc` moved by (`dx`, `dy`) without the user moving it
    /// ([`Session::view_kept_in_place`]): the agent follow's last view moves along.
    pub(crate) fn agent_follow_shift(&mut self, doc: u64, dx: f64, dy: f64) {
        if let Some(f) = self.agent_follow.as_mut().filter(|f| f.doc == doc) {
            f.shown.1 += dx;
            f.shown.2 += dy;
        }
    }

    /// The file whose view follows the agent, while one does.
    pub fn agent_follow_doc(&self) -> Option<u64> {
        self.agent_follow.as_ref().map(|f| f.doc)
    }

    /// End following when the agent's presence is gone at `now`, went to another file or is
    /// another agent's, the file closed, another file was chosen to be in front, or the user moved
    /// its view since the follow last left it. A request routed to another file for a moment
    /// (`document` on a control call, a background command) is no choice. True when it ended. The
    /// window calls it every frame; [`Session::execute_as`] before each command.
    pub fn agent_follow_check(&mut self, now: Instant) -> bool {
        let Some(f) = self.agent_follow.as_ref() else { return false };
        let (page, cx, cy, zoom) = f.shown;
        let front = self.ds().ok().map(|d| d.uid);
        let kept = self.agent_presence_at(now).is_some_and(|p| p.doc == f.doc && p.name == f.name)
            && (self.document_selection_revision == f.chosen || front == Some(f.doc))
            && self
                .docs
                .iter()
                .find(|d| d.uid == f.doc)
                .is_some_and(|ds| ds.page == page && same(ds.view.cx, cx) && same(ds.view.cy, cy) && same(ds.view.zoom, zoom));
        if !kept {
            self.agent_follow = None;
        }
        !kept
    }

    /// While following: show what the agent works on, on its page, fitting it unless all of it is
    /// in view already. An agent that only looked keeps the view where it is. `before`: where the
    /// agent's command started, and `label` its undo step's.
    pub(crate) fn agent_follow_apply(&mut self, before: Option<&Before>, label: Option<&str>) {
        let Some(f) = self.agent_follow.take() else { return };
        // Another agent at work, or in another file: the one followed is gone, so following ends.
        let Some((layers, last)) = self.agent_presence.as_ref().filter(|p| p.doc == f.doc && p.name == f.name).map(|p| (p.layers.clone(), p.page))
        else {
            return;
        };
        let chosen = self.document_selection_revision;
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == f.doc) else { return };
        let doc = ds.doc.clone();
        let was = (ds.page, ds.view.cx, ds.view.cy, ds.view.zoom);
        // Its layers' page, else (none left there) the page it last worked on.
        let page = layers
            .iter()
            .find_map(|n| doc.page_of(*n).filter(|p| p != n))
            .or_else(|| (doc.pages.contains(&last) && !doc.is_divider(last)).then_some(last));
        if let Some(page) = page {
            if page != ds.page {
                ds.open_page(page);
                ds.selection.clear();
                ds.text_edit = None;
            }
            let here: Vec<NodeId> = layers.iter().copied().filter(|n| doc.page_of(*n) == Some(page)).collect();
            if let Some(b) = doc.bounds_of(&here) {
                let v = &ds.view;
                let (x0, y0) = v.origin();
                let z = v.zoom.max(1e-9);
                let (x1, y1) = (x0 + v.vw / z, y0 + (v.vh - v.bottom_inset.max(0.0)) / z);
                if !(b.x0 >= x0 && b.y0 >= y0 && b.x1 <= x1 && b.y1 <= y1) {
                    // No closer than 100% (or the zoom it had, when closer), so a small layer shows
                    // with what is around it.
                    let max = v.zoom.clamp(1.0, ViewState::MAX_ZOOM);
                    ds.view.fit_selection(b, max);
                }
            }
        }
        let shown = (ds.page, ds.view.cx, ds.view.cy, ds.view.zoom);
        if shown != was {
            ds.revision += 1;
        }
        // Typing on the page left is a step of its own, never a gesture left open; the command,
        // made while that was open (and so in it), is a step of its own after it.
        let (from, selection) = before.filter(|b| b.0 == f.doc).map_or_else(|| (doc.clone(), Vec::new()), |b| (b.1.clone(), b.2.clone()));
        if self.end_left_text_session(f.doc, &from, was.0) && !Arc::ptr_eq(&from, &doc) {
            self.record(f.doc, label, from, selection, was.0);
        }
        // An explicit choice of file this command made counts from here only when it kept this
        // one in front; otherwise the check ends following.
        let chosen = if self.ds().is_ok_and(|d| d.uid == f.doc) { chosen } else { f.chosen };
        self.agent_follow = Some(AgentFollow { shown, chosen, ..f });
    }
}

/// `agent.follow {on?}`: start or stop following the agent at work in the open file.
fn follow(s: &mut Session, p: &Value) -> Result<Value> {
    let on = match p.get("on") {
        None | Some(Value::Null) => !s.agent_following(),
        Some(_) => boolean(p, "on").ok_or_else(|| bad("agent.follow", "`on` must be true or false"))?,
    };
    if !on {
        s.agent_unfollow();
        return Ok(json!({"following": false}));
    }
    let Some((doc, name)) = s.agent_here(Instant::now()).map(|p| (p.doc, p.name.clone())) else {
        return Err(bad("agent.follow", "no AI agent is at work in this file"));
    };
    // One view follows one at a time: following the agent stops following a person.
    s.live_unfollow();
    let ds = s.ds()?;
    let shown = (ds.page, ds.view.cx, ds.view.cy, ds.view.zoom);
    s.agent_follow = Some(AgentFollow { name: name.clone(), doc, shown, chosen: s.document_selection_revision });
    s.agent_follow_apply(None, None);
    Ok(json!({"following": true, "agent": name}))
}

/// The commands for an attached AI agent's presence.
pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "agent.follow",
        "Follow agent",
        "{on? (default: toggle)} → {following, agent?}: the view goes where the AI agent at work in the open file works, until it stops working, another file comes to the front, or you move the view",
        false,
        follow
    )]
}
