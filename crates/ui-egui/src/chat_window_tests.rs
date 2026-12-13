//! The Agent tab's conversation in an OS window of its own: the header's pop-out button or
//! `agent.window` moves it there with its history, composer and file; a turn sent from there acts
//! on the file of the window it was moved out of; closing the window puts it back in the side
//! panel; session restore opens it again; and a one-window build keeps it in the panel.

use egui::accesskit::{Node, Role};
use egui::{Key, Pos2, pos2, vec2};
use serde_json::{Value, json};

use crate::LeftTab;
use crate::chat::Entry;
use crate::present_tests::{Ui, setup};
use crate::present_window_tests::Second;

fn popped(u: &Ui) -> Value {
    u.app.inspect()["agentWindow"].clone()
}

/// The main window on the Agent tab, a conversation in it, and the screen reader on.
fn agent_tab() -> Ui {
    let (mut u, ..) = setup();
    u.ctx.enable_accesskit();
    u.app.ui.left_tab = LeftTab::Agent;
    u.app.ui.left_collapsed = false;
    u.frame(vec![]);
    u.app.chat.entries.push(Entry::User("Make a pricing card".into()));
    u.app.chat.entries.push(Entry::Assistant("Done: one card.".into()));
    u
}

fn button<'a>(nodes: &'a [Node], name: &str) -> Option<&'a Node> {
    nodes.iter().find(|n| n.role() == Role::Button && n.label() == Some(name))
}

/// The middle of the button named `name` in `nodes`.
fn middle(nodes: &[Node], name: &str) -> Option<Pos2> {
    let b = button(nodes, name)?.bounds()?;
    Some(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
}

/// The main window's screen-reader tree after a frame (empty without one).
fn main_tree(u: &mut Ui) -> Vec<Node> {
    u.frame_output(vec![]).platform_output.accesskit_update.map(|t| t.nodes.into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
}

fn click_main(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

#[test]
fn the_chat_pops_out_with_its_history_and_closing_its_window_puts_it_back() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let nodes = main_tree(&mut u);
    let at = middle(&nodes, "Open chat in a new window").expect("the header's pop-out button");
    click_main(&mut u, at);
    assert_eq!(popped(&u)["home"], json!(0), "moved out of the main window");
    assert_eq!(u.app.ui.left_tab, LeftTab::File, "the panel it left shows the layers");

    // Its window publishes its own screen-reader tree, with the conversation's controls.
    second.frame(&mut u, vec![]);
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    for name in ["Return chat to the side panel", "Connections", "New chat"] {
        assert!(button(&tree, name).is_some(), "{name} is named in the chat's window");
    }
    assert!(button(&main_tree(&mut u), "Open chat in a new window").is_none(), "the main window no longer draws the conversation");

    // The Agent tab in the side panel says where the conversation is.
    u.app.ui.left_tab = LeftTab::Agent;
    assert!(button(&main_tree(&mut u), "Show chat window").is_some());

    // The system closes the window: the conversation is back in the panel, its history intact.
    second.close(&mut u);
    assert_eq!(popped(&u), Value::Null);
    assert_eq!(u.app.ui.left_tab, LeftTab::Agent);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Make a pricing card")), "the history came back with it");
    assert!(button(&main_tree(&mut u), "Open chat in a new window").is_some(), "the conversation is in the panel again");
}

#[test]
fn the_command_moves_it_out_and_back_and_its_own_button_returns_it() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    u.run("agent.window", json!({"on": true}));
    assert!(popped(&u).is_object());
    u.run("agent.window", json!({"on": false}));
    assert_eq!(popped(&u), Value::Null);
    assert_eq!(u.app.ui.left_tab, LeftTab::Agent, "back in the side panel");
    // Without `on` it switches; the window's own button brings it back.
    u.run("agent.window", json!({}));
    assert!(popped(&u).is_object());
    second.frame(&mut u, vec![]);
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    let at = middle(&tree, "Return chat to the side panel").expect("the window's return button");
    second.click(&mut u, at);
    assert_eq!(popped(&u), Value::Null);
    assert_eq!(u.app.chat.entries.len(), 2, "the same conversation");
}

#[test]
fn a_one_window_build_keeps_the_chat_in_the_panel() {
    let mut u = agent_tab();
    assert!(button(&main_tree(&mut u), "Open chat in a new window").is_none(), "no pop-out button with one window");
    assert!(button(&main_tree(&mut u), "Connections").is_some(), "the header is there");
    u.run("agent.window", json!({"on": true}));
    assert_eq!(popped(&u), Value::Null, "the browser has one window");
    assert_eq!(u.app.ui.left_tab, LeftTab::Agent);
}

#[test]
fn a_turn_sent_from_the_chat_window_works_in_the_file_it_was_moved_out_of() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let file = u.app.session.ds().expect("a file").uid;
    // Another file in a window of its own, which last had the focus.
    u.run("file.new", json!({}));
    let index = u.app.session.docs.len() - 1;
    let other = crate::windows::open(&mut u.app, &u.ctx, Some(index), None, None).expect("a second window");
    u.frame(vec![]);
    assert_eq!(u.app.windows.focused, other);
    assert_eq!(u.app.session.ds().expect("the main window's file").uid, file);

    let (base, received) = crate::chat_tests::stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    u.app.chat.agents.providers.push(p);
    u.app.chat.agents.active = u.app.chat.agents.providers.len() - 1;

    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Add a frame");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame")), "sent from the chat's window");
    assert_eq!(u.app.chat.window, Some(0), "its tool calls go to the window it was moved out of, not the one last in front");
    assert_eq!(u.app.chat.document, Some(file), "and act on the file shown there");
    let body = received.recv_timeout(std::time::Duration::from_secs(10)).expect("the request reached the model");
    assert!(body.contains("Add a frame"));
}

#[test]
fn session_restore_opens_the_chat_window_again_where_it_was() {
    let mut u = agent_tab();
    let _second = Second::install(&u);
    u.run("agent.window", json!({"on": true}));
    let saved = crate::restore::snapshot(&u.app);
    assert!(saved.windows[0].agent_window.is_some(), "kept with the window it was moved out of");
    u.run("agent.window", json!({"on": false}));
    assert!(crate::restore::snapshot(&u.app).windows[0].agent_window.is_none());

    let session = json!({"windows": [{"tabs": [], "agentWindow": {"rect": [120.0, 80.0, 440.0, 700.0], "monitor": [0.0, 0.0, 1440.0, 900.0]}}]});
    u.run("session.restore", json!({"session": session}));
    u.frame(vec![]);
    assert_eq!(popped(&u)["home"], json!(0), "back in its own window");
    let place = &u.app.chat.popped.as_ref().expect("popped").geo;
    let b = crate::chat::window_builder(place, false);
    assert_eq!(b.position, Some(pos2(120.0, 80.0)), "where it was");
    assert_eq!(b.inner_size, Some(vec2(440.0, 700.0)));
}

#[test]
fn the_window_moves_resizes_and_has_its_buttons() {
    let place = crate::restore::Geometry { size: vec2(420.0, 720.0), ..Default::default() };
    for own_title_bar in [false, true] {
        let b = crate::chat::window_builder(&place, own_title_bar);
        assert_eq!(b.decorations, Some(!own_title_bar), "the system draws the frame unless the window draws its own title bar");
        assert_eq!((b.resizable, b.minimize_button, b.maximize_button), (Some(true), Some(true), Some(true)));
        assert_eq!(b.position, None, "a new window goes where the system puts it");
        assert_eq!(crate::chat::window_builder(&place, own_title_bar), b, "the same builder each frame: nothing moves it back");
    }
}
