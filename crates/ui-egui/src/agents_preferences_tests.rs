//! Preferences › AI agents… (#2963): the shared Agents page in a window of its own, offered with
//! the suite's `AI-MCP` flag, over the agent settings `figcraft-cli mcp` reads too.
#![cfg(not(target_arch = "wasm32"))]

use craft_automation::agents::AgentSwitch;
use egui::{Event, Key, Modifiers, Shape};

use crate::agents::Agents;
use crate::live_tests::{Harness, has_text, text_center, texts};

/// The window's agents link with the suite's flag `mcp_flag`; the launcher lets no agents in, so no
/// server starts.
fn with_agents(h: &mut Harness, mcp_flag: bool) {
    h.app.agents = Some(Agents::new(None, "FigCraft test".into(), AgentSwitch::fixed(mcp_flag, false), Box::new(|_, _| None)));
}

/// Preferences, then AI agents… from them.
fn agents_window(h: &mut Harness) -> Vec<Shape> {
    h.app.ui.preferences = true;
    let shapes = h.frames(3);
    h.click(text_center(&shapes, "AI agents…"));
    h.frames(3)
}

// The launcher's switch is the one consent: with the suite's flag Preferences offer the agent
// settings, all on screen; without the flag there is nothing to set.
#[test]
fn the_agent_settings_are_offered_with_the_suites_flag() {
    let (mut h, _) = Harness::new();
    with_agents(&mut h, false);
    h.app.ui.preferences = true;
    assert!(!has_text(&h.frames(3), "AI agents…"), "no flag, no agent settings");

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
