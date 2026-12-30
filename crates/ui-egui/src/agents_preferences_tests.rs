//! Preferences › AI agents… (#2963): the shared Agents page in a window of its own, over the agent
//! settings `figcraft-cli mcp` reads too. Without the suite's `AI-MCP` flag it holds the person's own
//! consent (Let AI agents use this window) with Allow Agent Control and Control Port; with it, the launcher's switch decides and the page
//! adds the rest.
#![cfg(not(target_arch = "wasm32"))]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use craft_automation::agents::AgentSwitch;
use craft_host::Files as _;
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Shape, TouchPhase, vec2};

use crate::agents::Agents;
use crate::live_tests::{Harness, has_text, text_center, texts};
use crate::{DialogFuture, Services};

/// The window's agents link with the suite's flag `mcp_flag`; the launcher lets no agents in, so no
/// server starts.
fn with_agents(h: &mut Harness, mcp_flag: bool) {
    h.app.agents = Some(Agents::new(None, "FigCraft test".into(), AgentSwitch::fixed(mcp_flag, false), Box::new(|_, _| None)));
}

/// Preferences, scrolled down to their end, then AI agents… from them.
fn agents_window(h: &mut Harness) -> Vec<Shape> {
    h.app.ui.preferences = true;
    let shapes = h.frames(3);
    let over = text_center(&shapes, "Keep tool selected after use");
    let wheel = Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        source: MouseWheelSource::Unknown,
        delta: vec2(0.0, -2000.0),
        phase: TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(over), wheel]);
    let shapes = h.frames(30);
    h.click(text_center(&shapes, "AI agents…"));
    h.frames(3)
}

// Without the suite's flag Preferences offer the person's own consent, as PhotoCraft keeps it, with
// Allow Agent Control and Control Port, and none of what the flag adds. With the flag, all the agent
// settings, on screen.
#[test]
fn the_agent_settings_are_offered_with_and_without_the_suites_flag() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, false);
    let shapes = agents_window(&mut h);
    assert!(h.app.ui.agent_settings, "no flag: the consent is still the person's to give");
    for label in ["Let AI agents use this window", "Allow Agent Control", "Control Port"] {
        assert!(has_text(&shapes, label), "{label} without the flag");
    }
    for label in ["Folder agents can open from", "Servers agents can reach"] {
        assert!(!has_text(&shapes, label), "{label} comes with the flag");
    }
    h.app.ui.agent_settings = false;

    with_agents(&mut h, true);
    let shapes = agents_window(&mut h);
    assert!(h.app.ui.agent_settings);
    for label in ["Control Port", "Folder agents can open from", "Folder agents can save to", "Servers agents can reach"] {
        let Some((_, p, size)) = texts(&shapes).into_iter().find(|(t, _, _)| t == label) else { panic!("{label}") };
        assert!(p.y >= 0.0 && p.y + size.y <= 900.0, "{label} is on screen: {p:?}");
    }
}

// A folder typed on the page is kept in the preferences (`pref.agents`), where the CLI reads it.
#[test]
fn a_folder_typed_on_the_agent_settings_is_kept() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, true);
    let shapes = agents_window(&mut h);
    // The last "None" is the empty save-to field (open from comes first).
    let Some((_, p, size)) = texts(&shapes).into_iter().rfind(|(t, _, _)| t == "None") else { panic!("no empty folder field") };
    h.click(p + size / 2.0);
    h.frame(vec![Event::Text("C:/work".into())]);
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    h.frame(vec![key(Key::Enter)]);
    h.frames(2);
    assert_eq!(h.app.session.prefs.agents.write_root, "C:/work");
    assert!(h.app.session.prefs.agents.read_root.is_empty(), "only the field typed in changed");
}

/// Folder dialogs that answer in turn; `None` is a cancelled one.
struct FolderDialogs(Rc<RefCell<VecDeque<Option<PathBuf>>>>);

impl Services for FolderDialogs {
    fn pick_folder(&mut self, _title: &str) -> DialogFuture {
        Box::pin(std::future::ready(self.0.borrow_mut().pop_front().flatten()))
    }
}

// Browse… beside each folder opens the folder dialog and keeps what is picked; a cancelled one
// leaves the folder as it was (#3975).
#[test]
fn a_folder_picked_with_browse_on_the_agent_settings_is_kept() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, true);
    let answers = Rc::new(RefCell::new(VecDeque::from([Some("/work/in".into()), Some("/work/out".into()), None])));
    h.app.services = Box::new(FolderDialogs(Rc::clone(&answers)));
    let mut shapes = agents_window(&mut h);
    // Open from comes first, save to second.
    for row in [0, 1, 0] {
        let Some((_, p, size)) = texts(&shapes).into_iter().filter(|(t, _, _)| t == "Browse…").nth(row) else { panic!("no Browse…") };
        h.click(p + size / 2.0);
        shapes = h.frames(3);
    }
    assert!(answers.borrow().is_empty(), "each click opened a dialog, the cancelled one too");
    assert_eq!(h.app.session.prefs.agents.read_root, "/work/in");
    assert_eq!(h.app.session.prefs.agents.write_root, "/work/out");
    assert_eq!(h.app.host_files.last_folder("agents"), Some("/work/out".into()), "the last folder picked, not the cancelled pick");
}

// A server typed on the page is allowed to agents (`pref.agents` `allowedServers`); a key is refused.
#[test]
fn a_server_typed_on_the_agent_settings_is_allowed() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, true);
    let shapes = agents_window(&mut h);
    h.click(text_center(&shapes, "One ws:// or wss:// address per line, without a key"));
    h.frame(vec![Event::Text("wss://figcraft.example.com/".into())]);
    // Clicking away commits the field.
    h.click(text_center(&shapes, "Servers agents can reach"));
    h.frames(2);
    assert_eq!(h.app.session.prefs.agent_servers, ["wss://figcraft.example.com/"]);
    assert!(h.app.session.prefs.agents.write_root.is_empty(), "the folders stay as they were");
}

// A list the command refuses stays in the field to be corrected, and the saved list is unchanged.
#[test]
fn a_refused_server_list_stays_in_the_field() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, true);
    let shapes = agents_window(&mut h);
    h.click(text_center(&shapes, "One ws:// or wss:// address per line, without a key"));
    h.frame(vec![Event::Text("https://figcraft.example.com/".into())]);
    h.click(text_center(&shapes, "Servers agents can reach"));
    let shapes = h.frames(2);
    assert!(h.app.session.prefs.agent_servers.is_empty(), "nothing is allowed");
    assert!(has_text(&shapes, "https://figcraft.example.com/"), "the refused text is still there to fix");
}

// The consent is a checkbox a screen reader names by its label and a keyboard reaches, off by
// default; turning it on keeps the choice where `figcraft-cli mcp` reads it and lets agents in.
#[test]
fn the_consent_is_a_named_checkbox_that_keeps_the_choice() {
    use egui::accesskit::{Action, Role, Toggled};
    let (mut h, _) = Harness::new();
    with_agents(&mut h, false);
    agents_window(&mut h);
    h.ctx.enable_accesskit();
    h.frames(1);
    let checkbox = |h: &mut Harness| {
        let nodes = h.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        nodes
            .into_iter()
            .map(|(_, n)| n)
            .find(|n| n.role() == Role::CheckBox && n.label().is_some_and(|l| l.starts_with("Let AI agents use this window")))
            .expect("a checkbox named Let AI agents use this window")
    };
    let node = checkbox(&mut h);
    assert_eq!(node.toggled(), Some(Toggled::False), "off by default");
    assert!(node.supports_action(Action::Focus), "the keyboard reaches it");
    let consent = |h: &Harness| figcraft_engine::agents_consent(h.app.session.prefs.connect_agents);
    assert!(!consent(&h));
    let b = node.bounds().expect("where it is drawn");
    h.click(egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    h.frames(2);
    assert_eq!(h.app.session.prefs.connect_agents, Some(true), "kept in the preferences");
    assert!(consent(&h), "agents may use the window now");
    assert_eq!(checkbox(&mut h).toggled(), Some(Toggled::True));
}
