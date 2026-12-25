//! The Agent tab's conversation in an OS window of its own: the header's pop-out button or
//! `agent.window` moves it there with its history, composer and file; a turn sent from there acts
//! on the file of the window it was moved out of; closing the window puts it back in the side
//! panel; session restore opens it again; and a one-window build keeps it in the panel.

use egui::accesskit::{Node, Role};
use egui::{Key, Pos2, RawInput, Rect, ViewportId, ViewportInfo, pos2, vec2};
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
    // The browser's Actions palette doesn't offer it either; the desktop app's search finds it.
    let found = |browser| {
        crate::menus::command_sections_on("chat in a new window", browser)
            .iter()
            .any(|(_, rows)| rows.iter().any(|r| r.key == "command:agent.window"))
    };
    assert!(found(false), "the desktop app's Actions search finds it");
    assert!(!found(true), "the browser's doesn't");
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

    // The model answers the request with one canvas edit, then with words.
    let base = edits_once().expect("stand-in");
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

    // The tool call crosses the bridge and the control channel like any agent request.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while u.app.chat.running && std::time::Instant::now() < deadline {
        second.frame(&mut u, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!u.app.chat.running, "the turn finished: {:?}", u.app.chat.entries);
    assert!(has_layer(&u, file, EDIT_NAME), "the edit landed in the file the chat was moved out of: {:?}", u.app.chat.entries);
    let other_file = u.app.windows.list.iter().find(|w| w.id == other).and_then(|w| w.docs.first().copied()).expect("its file");
    assert!(!has_layer(&u, other_file, EDIT_NAME), "not in the window last in front");
}

/// The name of the frame the stand-in model asks for.
const EDIT_NAME: &str = "From the chat";

/// Whether open file `uid` has a layer named `name`.
fn has_layer(u: &Ui, uid: u64, name: &str) -> bool {
    u.app.session.docs.iter().find(|d| d.uid == uid).is_some_and(|d| d.doc.ids().any(|i| d.doc.node(i).is_some_and(|n| n.name == name)))
}

/// A stand-in OpenAI-compatible model: its first answer asks for one `node.create` of a frame
/// named [`EDIT_NAME`], every later one says "Done.".
fn edits_once() -> Option<String> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    std::thread::spawn(move || {
        let mut answered = 0;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (request, _) = crate::chat_tests::read_request(&stream);
            let (kind, reply) = if request.starts_with("GET") {
                ("application/json", json!({"data": []}).to_string())
            } else {
                answered += 1;
                let chunk = if answered == 1 {
                    let args = json!({"command": "node.create", "params": {"type": "frame", "name": EDIT_NAME, "x": 0, "y": 0, "width": 100, "height": 100}});
                    let call = json!({"index": 0, "id": "c1", "function": {"name": "run_command", "arguments": args.to_string()}});
                    json!({"choices": [{"delta": {"tool_calls": [call]}, "finish_reason": "tool_calls"}]})
                } else {
                    json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]})
                };
                ("text/event-stream", format!("data: {chunk}\n\ndata: [DONE]\n\n"))
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            let _ = stream.flush();
        }
    });
    Some(format!("http://{addr}/v1"))
}

#[test]
fn the_chat_window_stays_open_over_home_and_closes_back_into_the_panel() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let _ = second.tree();
    // Home fills the window it was moved out of: the chat's window is still asked for.
    u.app.ui.home = true;
    second.frame(&mut u, vec![]);
    assert!(!second.tree().nodes.is_empty(), "the chat's window drew over Home");
    assert!(popped(&u).is_object());
    // Closed the usual way while Home shows: back in the side panel, history intact.
    second.close(&mut u);
    assert_eq!(popped(&u), Value::Null);
    u.app.ui.home = false;
    assert!(button(&main_tree(&mut u), "Open chat in a new window").is_some(), "the conversation is in the panel again");
    assert_eq!(u.app.chat.entries.len(), 2);
}

/// The main window and a second window with a saved file of its own (a session keeps the windows
/// of saved files).
fn two_windows() -> Option<(Ui, Second, u64)> {
    two_windows_with(true)
}

/// The main window and a second window with a file of its own: saved, or like the main window's
/// a new file never saved, with the same name.
fn two_windows_with(saved: bool) -> Option<(Ui, Second, u64)> {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let name = u.app.session.ds().ok()?.doc.name.clone();
    u.run("file.new", json!({"name": name}));
    if saved {
        let dir = std::env::temp_dir().join(format!("figcraft-chat-window-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("other.figcraft");
        u.run("file.saveAs", json!({"path": path.to_string_lossy()}));
    }
    let index = u.app.session.docs.len() - 1;
    let other = crate::windows::open(&mut u.app, &u.ctx, Some(index), None, None).ok()?;
    u.frame(vec![]);
    Some((u, second, other))
}

#[test]
fn showing_the_chat_window_from_another_window_keeps_its_file_and_asking_there_moves_it() {
    let (mut u, _second, other) = two_windows().expect("a second window");
    u.run("agent.window", json!({"on": true}));
    assert_eq!(popped(&u)["home"], json!(0));
    // Show chat window in the other window's Agent tab, or the command run there: only to the front.
    let ctx = u.ctx.clone();
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::set_window(app, &ctx, Some(true)));
    assert_eq!(popped(&u)["home"], json!(0), "still working in the file it was moved out of");
    // Ask agent… there makes that window's file the chat's.
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, None));
    assert_eq!(popped(&u)["home"], json!(other));
}

/// Main-window passes that ask for nothing, until the main window waits to be woken.
fn idle_main(u: &Ui) {
    for _ in 0..4 {
        if !u.ctx.has_requested_repaint_for(&ViewportId::ROOT) {
            return;
        }
        u.ctx.run_ui(RawInput::default(), |_| {}).textures_delta.clear();
    }
    assert!(!u.ctx.has_requested_repaint_for(&ViewportId::ROOT), "the main window is idle");
}

/// Whether the main window was asked to draw.
fn main_woken(u: &Ui) -> bool {
    u.ctx.has_requested_repaint_for(&ViewportId::ROOT)
}

#[test]
fn moving_or_closing_the_chat_window_of_another_window_is_saved_while_the_main_window_is_idle() {
    let (mut u, _second, other) = two_windows().expect("a second window");
    let ctx = u.ctx.clone();
    idle_main(&u);
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::set_window(app, &ctx, Some(true)));
    assert_eq!(popped(&u)["home"], json!(other));
    assert!(main_woken(&u), "opened from the other window: the main window is told");
    u.frame(vec![]);

    // The other window draws (the main one doesn't) while the person moves the chat's window.
    let place = Rect::from_min_size(pos2(1500.0, 120.0), vec2(460.0, 700.0));
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let id = viewport.ids.this;
        let mut input = RawInput { viewport_id: id, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, place.size())), ..Default::default() };
        input.viewports.insert(id, ViewportInfo { outer_rect: Some(place), inner_rect: Some(place), ..Default::default() });
        let mut draw = viewport.viewport_ui_cb;
        ctx.run_ui(input, |ui| draw(ui)).textures_delta.clear();
    });
    idle_main(&u);
    let mut input = RawInput { viewport_id: crate::windows::viewport(other), ..Default::default() };
    input.viewports.insert(crate::windows::viewport(other), ViewportInfo::default());
    let app = &mut u.app;
    ctx.run_ui(input, |ui| {
        crate::windows::as_window(app, other, |app| crate::chat::show_window(app, ui.ctx()));
    })
    .textures_delta
    .clear();
    assert_eq!(u.app.chat.popped.as_ref().and_then(|p| p.geo.pos), Some(place.min), "the chat's window drew where it was moved");
    assert!(main_woken(&u), "a move in the other window wakes the main window");
    // The main window's frame it wakes for keeps the new place.
    u.frame(vec![]);
    let kept = |u: &Ui| u.app.session.prefs.session.windows.iter().find_map(|w| w.agent_window).and_then(|p| p.rect);
    assert_eq!(kept(&u), Some([1500.0, 120.0, 460.0, 700.0]), "where it was moved to");

    // Closed from the other window: the main window is told, and the saved session drops it.
    idle_main(&u);
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::set_window(app, &ctx, Some(false)));
    assert!(main_woken(&u), "closing it wakes the main window");
    u.frame(vec![]);
    assert_eq!(kept(&u), None);

    // Moved out of the main window, then Ask agent… in the other one: the session follows it there.
    u.run("agent.window", json!({"on": true}));
    let owner = |u: &Ui| u.app.session.prefs.session.windows.iter().position(|w| w.agent_window.is_some());
    assert_eq!(owner(&u), Some(0));
    idle_main(&u);
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, None));
    assert_eq!(popped(&u)["home"], json!(other));
    assert!(main_woken(&u), "the new owner wakes the main window");
    u.frame(vec![]);
    assert_eq!(owner(&u), Some(1), "saved with the window it works in now");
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

    // Saved where the system never said where it was: the chat's own size, not an editor's.
    u.run("agent.window", json!({"on": false}));
    let session = json!({"windows": [{"tabs": [], "agentWindow": {"maximized": false}}]});
    u.run("session.restore", json!({"session": session}));
    u.frame(vec![]);
    let place = &u.app.chat.popped.as_ref().expect("popped").geo;
    let b = crate::chat::window_builder(place, false);
    assert_eq!(b.position, None);
    assert_eq!(b.inner_size, Some(crate::chat::WINDOW_SIZE));

    // Resized where the system says how big the window is but not where: that size comes back.
    let resized = vec2(510.0, 660.0);
    let mut input = RawInput::default();
    let info = ViewportInfo { inner_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), resized)), outer_rect: None, ..Default::default() };
    input.viewports.insert(ViewportId::ROOT, info);
    let measure = egui::Context::default();
    let _ = measure.run_logic(&input, |ctx| {
        if let Some(p) = u.app.chat.popped.as_mut() {
            p.geo.track(ctx);
        }
    });
    let saved = crate::restore::snapshot(&u.app);
    let place = saved.windows[0].agent_window.expect("kept");
    assert_eq!((place.rect, place.size), (None, Some([resized.x, resized.y])), "its size without a place");
    u.run("agent.window", json!({"on": false}));
    let session = serde_json::to_value(&saved).expect("a session");
    u.run("session.restore", json!({"session": session}));
    u.frame(vec![]);
    let place = &u.app.chat.popped.as_ref().expect("popped").geo;
    let b = crate::chat::window_builder(place, false);
    assert_eq!((b.position, b.inner_size), (None, Some(resized)), "back at the size it had");
}

#[test]
fn the_chat_window_is_kept_when_the_window_it_left_is_not() {
    let mut u = agent_tab();
    let _second = Second::install(&u);
    // Moved out of a window holding only a file never saved, which the session doesn't keep.
    u.run("file.new", json!({}));
    let index = u.app.session.docs.len() - 1;
    let other = crate::windows::open(&mut u.app, &u.ctx, Some(index), None, None).expect("a second window");
    u.frame(vec![]);
    let ctx = u.ctx.clone();
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::set_window(app, &ctx, Some(true)));
    assert_eq!(popped(&u)["home"], json!(other));
    let saved = crate::restore::snapshot(&u.app);
    assert_eq!(saved.windows.len(), 1, "the other window isn't kept");
    assert!(saved.windows[0].agent_window.is_some(), "the chat's window is, with the main window");

    // A saved window none of whose files reopen: its chat window comes back with the main window.
    u.run("agent.window", json!({"on": false}));
    let gone = std::env::temp_dir().join(format!("figcraft-chat-gone-{}", std::process::id())).join("gone.figcraft");
    let session = json!({"windows": [
        {"tabs": []},
        {"tabs": [{"path": gone.to_string_lossy()}], "agentWindow": {"rect": [200.0, 100.0, 420.0, 720.0], "monitor": [0.0, 0.0, 1440.0, 900.0]}}
    ]});
    u.run("session.restore", json!({"session": session}));
    u.frame(vec![]);
    assert_eq!(popped(&u)["home"], json!(0), "back in its own window, working in the main window");
    let place = &u.app.chat.popped.as_ref().expect("popped").geo;
    assert_eq!(crate::chat::window_builder(place, false).position, Some(pos2(200.0, 100.0)), "where it was");
}

#[test]
fn returning_the_chat_from_another_window_docks_it_with_its_own_file() {
    returns_with_its_own_file(true).expect("two windows and their files");
}

#[test]
fn returning_the_chat_keeps_two_new_files_of_one_name_apart() {
    returns_with_its_own_file(false).expect("two windows and their files");
}

/// The chat moved out of the main window, returned from the other one (whose file is `saved`, or
/// is new with the main window's file's name), then each window's Agent panel drawn in turn.
fn returns_with_its_own_file(saved: bool) -> Option<()> {
    let (mut u, second, other) = two_windows_with(saved)?;
    let file = u.app.session.ds().ok()?.uid;
    if !saved {
        let unsaved: Vec<_> = u.app.session.docs.iter().map(|d| (d.path.clone(), d.doc.name.clone())).collect();
        assert!(unsaved.len() == 2 && unsaved.iter().all(|d| d == &unsaved[0] && d.0.is_none()), "two new files of one name: {unsaved:?}");
    }
    // Conversations kept on disk, as the app keeps them, so each file's comes back.
    let dir = std::env::temp_dir().join(format!("figcraft-chat-return-{}-{saved}", std::process::id()));
    u.app.chat.chats_dir = Some(dir.clone());
    u.run("agent.window", json!({"on": true}));
    let key = u.app.chat.doc_key.clone();
    // This file's conversation, an unsent draft and an attached image.
    u.app.chat.entries = vec![Entry::User("Make a pricing card".into()), Entry::Assistant("Done: one card.".into())];
    u.app.chat.draft = "unsent".into();
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    assert_eq!(u.app.chat.images.len(), 1);
    second.frame(&mut u, vec![]);
    // Return chat to the side panel, in the other window's Agent tab.
    idle_main(&u);
    crate::windows::as_window(&mut u.app, other, |app| {
        app.ui.left_tab = LeftTab::Agent;
        crate::chat::set_window(app, &ctx, Some(false));
    });
    assert!(main_woken(&u), "the window it belongs to is asked to draw");
    // That window's frame takes it back into its panel, with its conversation and draft.
    second.frame(&mut u, vec![]);
    assert_eq!(popped(&u), Value::Null);
    assert_eq!(u.app.ui.left_tab, LeftTab::Agent, "in the panel of the window it was moved out of");
    assert_eq!((u.app.chat.entries.len(), u.app.chat.draft.as_str()), (2, "unsent"), "its history and draft");
    assert_eq!(u.app.session.ds().ok()?.uid, file);
    assert!(button(&main_tree(&mut u), "Open chat in a new window").is_some(), "the conversation is in its panel");
    assert_eq!(u.app.chat.draft, "unsent", "still the draft of its own file's conversation");

    // The other window, still on its Agent tab, draws its own file's conversation: A's draft and
    // image aren't in its composer, so nothing of them can be sent to that file.
    let mut input = RawInput { viewport_id: crate::windows::viewport(other), ..Default::default() };
    input.viewports.insert(crate::windows::viewport(other), ViewportInfo::default());
    let app = &mut u.app;
    ctx.run_ui(input, |ui| {
        crate::windows::as_window(app, other, |app| crate::chat::panel(app, ui));
    })
    .textures_delta
    .clear();
    assert_ne!(u.app.chat.doc_key, key, "the other window's file's conversation");
    assert!(u.app.chat.draft.is_empty() && u.app.chat.images.is_empty(), "an empty composer there");
    assert!(u.app.chat.entries.is_empty());
    // Back in the first window: its conversation, draft and image, together, for its own file.
    u.frame(vec![]);
    assert_eq!(u.app.chat.doc_key, key);
    assert_eq!((u.app.chat.entries.len(), u.app.chat.draft.as_str(), u.app.chat.images.len()), (2, "unsent", 1));
    let _ = std::fs::remove_dir_all(&dir);
    Some(())
}

/// A PNG of two by two pixels.
fn png() -> Vec<u8> {
    let mut png = Vec::new();
    let _ = image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    png
}

#[test]
fn saving_the_file_keeps_its_conversation_and_what_its_composer_holds() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    // Conversations kept on disk, as the app keeps them.
    let dir = std::env::temp_dir().join(format!("figcraft-chat-saved-{}", std::process::id()));
    let chats = dir.join("agent-chats");
    let _ = std::fs::create_dir_all(&chats);
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone().expect("the file's conversation");
    // Its history, the model's context, a request held in the queue, a draft and an image.
    u.app.chat.entries = vec![Entry::User("Make a pricing card".into()), Entry::Assistant("Done: one card.".into())];
    let _ = std::fs::write(chats.join(format!("{key}.context.json")), model_context().to_string());
    u.app.chat.queue.push("Then a footer".into());
    u.app.chat.turn_failed = true;
    u.app.chat.draft = "unsent".into();
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    assert_eq!(u.app.chat.images.len(), 1);
    // Saved under a name for the first time: the same open file, now with a path.
    u.run("file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    second.frame(&mut u, vec![]);
    let now = u.app.chat.doc_key.clone().expect("the file's conversation");
    assert_ne!(now, key, "kept under the file's new name");
    assert_eq!(u.app.chat.entries.len(), 2, "its history");
    assert_eq!(u.app.chat.queue.iter().map(|q| q.draft.as_str()).collect::<Vec<_>>(), ["Then a footer"], "its queue");
    assert_eq!((u.app.chat.draft.as_str(), u.app.chat.images.len()), ("unsent", 1), "the draft and its image are still in the composer");
    // Kept under the new name's own files, the model's context with it; the old name keeps its own.
    let read = |key: &str, ext: &str| std::fs::read_to_string(chats.join(format!("{key}.{ext}"))).unwrap_or_default();
    assert!(read(&now, "context.json").contains("the model's context"), "the model's context goes on under the new name");
    assert!(read(&now, "ui.json").contains("Make a pricing card"), "and the history");
    assert!(read(&key, "context.json").contains("the model's context") && read(&key, "ui.json").contains("Make a pricing card"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model context file as the agent keeps it: one exchange, and a command-line agent's session.
fn model_context() -> Value {
    json!({
        "version": 1,
        "messages": [{"role": "User", "blocks": [{"Text": "the model's context"}]}],
        "usage": {"input": 7, "output": 3},
        "cli_kind": "claudeCode",
        "cli_session": "the-original-session",
    })
}

/// One frame of window `window`, which draws the chat's window when the chat works in its file.
fn draw_chat_in(u: &mut Ui, window: u64) {
    let ctx = u.ctx.clone();
    let mut input = RawInput { viewport_id: crate::windows::viewport(window), ..Default::default() };
    input.viewports.insert(crate::windows::viewport(window), ViewportInfo::default());
    let app = &mut u.app;
    ctx.run_ui(input, |ui| {
        crate::windows::as_window(app, window, |app| crate::chat::show_window(app, ui.ctx()));
    })
    .textures_delta
    .clear();
}

#[test]
fn a_quick_action_asked_in_another_file_during_a_turn_waits_for_that_file() {
    let (mut u, second, other) = two_windows().expect("a second window");
    let file = u.app.session.ds().expect("the main window's file").uid;
    let other_file = u.app.windows.list.iter().find(|w| w.id == other).and_then(|w| w.docs.first().copied()).expect("its file");
    let base = edits_once().expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    u.app.chat.agents.providers.push(p);
    u.app.chat.agents.active = u.app.chat.agents.providers.len() - 1;
    u.run("agent.window", json!({"on": true}));
    // The other file's composer holds a draft and an image of the person's own.
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, None));
    draw_chat_in(&mut u, other);
    u.app.chat.draft = "my own".into();
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "mine.png".into(), &png());
    // Then the chat works in the main window's file again.
    crate::chat::ask(&mut u.app, None);
    second.frame(&mut u, vec![]);
    assert_eq!(popped(&u)["home"], json!(0));
    let key = u.app.chat.doc_key.clone();
    assert!(u.app.chat.draft.is_empty() && u.app.chat.images.is_empty(), "the other file's composer waits for it");
    u.app.chat.draft = "unsent".into();

    // A turn for the main window's file is running when a quick action is picked in the other one.
    u.app.chat.running = true;
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, Some("Add a frame")));
    assert_eq!(popped(&u)["home"], json!(0), "the chat's window stays with the running turn's file until it is over");
    assert!(u.app.chat.queue.is_empty(), "not queued behind the running turn's conversation");
    assert_eq!(
        (u.app.chat.doc_key.clone(), u.app.chat.draft.as_str()),
        (key.clone(), "unsent"),
        "the running conversation and its draft as they were"
    );
    // Typed in the chat's window meanwhile, a request meant for the other file goes nowhere: its
    // composer takes nothing until the window works in that file.
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "For the other file");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.queue.is_empty(), "nothing queued for the running turn's file");
    assert_eq!((u.app.chat.doc_key.clone(), u.app.chat.draft.as_str()), (key.clone(), "unsent"), "its draft as it was");
    assert_eq!(popped(&u)["home"], json!(0));

    // The turn ends: the chat's window moves on, drawn in the other window's frames, and sends the
    // quick action in that file's conversation, acting on that file.
    u.app.chat.running = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::time::Instant::now() < deadline && !u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame")) {
        second.frame(&mut u, vec![]);
        draw_chat_in(&mut u, other);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(popped(&u)["home"], json!(other), "then the chat's window works in the file it was asked for in");
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame")), "sent in that file's conversation");
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "unsent")));
    assert_ne!(u.app.chat.doc_key, key);
    assert_eq!((u.app.chat.window, u.app.chat.document), (Some(other), Some(other_file)), "its tool calls act on the file it was asked in");
    assert_ne!(u.app.chat.document, Some(file));
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::Refs { images, .. } if !images.is_empty())), "sent without the person's image");
    assert_eq!((u.app.chat.draft.as_str(), u.app.chat.images.len()), ("my own", 1), "the person's draft and image are still in its composer");
}

/// Use the stand-in model at `base`.
fn connect(u: &mut Ui, base: &str) {
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, base);
    p.model = "m".into();
    p.api_key = "k".into();
    u.app.chat.agents.providers.push(p);
    u.app.chat.agents.active = u.app.chat.agents.providers.len() - 1;
}

/// The main window's frames, drawing the chat's window, until its turn and queue are done.
fn finish_turns(u: &mut Ui, second: &Second) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while (u.app.chat.running || !u.app.chat.queue.is_empty()) && std::time::Instant::now() < deadline {
        second.frame(u, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!u.app.chat.running && u.app.chat.queue.is_empty(), "the turns finished: {:?}", u.app.chat.entries);
}

/// A folder of its own for one test, with an `agent-chats` folder the chat keeps its files in.
fn chats_in(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-{name}-{}", std::process::id()));
    let _ = std::fs::create_dir_all(dir.join("agent-chats"));
    dir
}

#[test]
fn saving_during_a_turn_keeps_the_finished_exchange_for_the_next_request() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-turn-save");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let (base, bodies) = crate::chat_tests::stand_in(json!({"data": []})).expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running, "the turn runs");
    // Saved under a name for the first time while the turn runs (its answer may already be in).
    u.run("file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    finish_turns(&mut u, &second);
    second.type_text(&mut u, "Now a footer");
    second.key(&mut u, Key::Enter);
    finish_turns(&mut u, &second);
    let wait = std::time::Duration::from_secs(10);
    let _first = bodies.recv_timeout(wait).expect("the first request");
    let next = bodies.recv_timeout(wait).expect("the next request");
    assert!(next.contains("Now a footer"), "{next}");
    assert!(next.contains("Make a pricing card") && next.contains("Done."), "the next request carries the finished exchange: {next}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_saved_while_another_files_conversation_shows_keeps_its_own() {
    let (mut u, second, other) = two_windows().expect("a second window");
    let dir = chats_in("chat-parked-save");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone();
    let chats = dir.join("agent-chats");
    // The main window's file: its history, the model's context and a request held in its queue.
    u.app.chat.entries = vec![Entry::User("Make a pricing card".into()), Entry::Assistant("Done: one card.".into())];
    let original = chats.join(format!("{}.context.json", key.clone().unwrap_or_default()));
    let _ = std::fs::write(&original, model_context().to_string());
    u.app.chat.queue.push("Then a footer".into());
    u.app.chat.turn_failed = true;
    // The chat's window works in the other file for a while...
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, None));
    draw_chat_in(&mut u, other);
    assert!(u.app.chat.entries.is_empty() && u.app.chat.queue.is_empty(), "the other file's conversation");
    // ...while the main window's file is saved under a name.
    let path = dir.join("saved.figcraft");
    u.run("file.saveAs", json!({"path": path.to_string_lossy()}));
    u.frame(vec![]);
    // Kept under the new name at once, before its conversation shows again: the next session, which
    // opens the file by its new name, finds it there.
    let saved = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    let new = crate::chat::slug(&saved);
    let read = |ext: &str| std::fs::read_to_string(chats.join(format!("{new}.{ext}"))).unwrap_or_default();
    assert!(read("ui.json").contains("Make a pricing card"), "its history under the new name");
    let copied: Value = serde_json::from_str(&read("context.json")).unwrap_or_default();
    assert_eq!(copied["usage"]["input"], json!(7), "the model's context under the new name: {copied}");
    // Its command-line agent conversation is a new one, never the original's, told what was said;
    // the file under the old name still resumes its own.
    assert_eq!(copied.get("cli_session"), None, "{copied}");
    assert!(copied["cli_seed"].as_str().is_some_and(|s| s.contains("Make a pricing card")), "{copied}");
    let kept: Value = serde_json::from_slice(&std::fs::read(&original).unwrap_or_default()).unwrap_or_default();
    assert_eq!(kept["cli_session"], json!("the-original-session"));
    assert_eq!(popped(&u)["home"], json!(other), "while the other file's conversation still shows");
    // Back to it: its conversation, under its new name.
    crate::chat::ask(&mut u.app, None);
    second.frame(&mut u, vec![]);
    assert_eq!(u.app.chat.doc_key.as_deref(), Some(new.as_str()), "the file's new name");
    assert_ne!(u.app.chat.doc_key, key);
    assert_eq!(u.app.chat.entries.len(), 2, "its history");
    assert_eq!(u.app.chat.queue.iter().map(|q| q.draft.as_str()).collect::<Vec<_>>(), ["Then a footer"], "its queue");
    u.app.chat.list_conversations();
    assert!(u.app.chat.past.iter().any(|p| p.current && p.title == "Make a pricing card"), "listed as its current chat");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in OpenAI-compatible model that hands each request's body over and answers "Done.",
/// the first time only once `release` gets a message: its turn runs until the test lets it end.
fn held_stand_in() -> Option<(String, std::sync::mpsc::Receiver<String>, std::sync::mpsc::Sender<()>)> {
    held_stand_in_at(1)
}

/// [`held_stand_in`] holding the `nth` request (from 1) instead of the first.
fn held_stand_in_at(nth: usize) -> Option<(String, std::sync::mpsc::Receiver<String>, std::sync::mpsc::Sender<()>)> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (bodies, received) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let mut posts = 0;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (request, body) = crate::chat_tests::read_request(&stream);
            let (kind, reply) = if request.starts_with("GET") {
                ("application/json", json!({"data": []}).to_string())
            } else {
                let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
                posts += 1;
                if posts == nth {
                    let _ = released.recv_timeout(std::time::Duration::from_secs(30));
                }
                let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                ("text/event-stream", format!("data: {done}\n\ndata: [DONE]\n\n"))
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            let _ = stream.flush();
        }
    });
    Some((format!("http://{addr}/v1"), received, release))
}

#[test]
fn a_request_queued_during_a_turn_goes_with_its_own_image() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let (base, bodies, release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running);
    // Queued with a screenshot while the turn runs.
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    second.type_text(&mut u, "Rebuild this screenshot");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "queued");
    assert!(u.app.chat.images.is_empty(), "the image went with it");
    // Then the person starts another request with an image of its own, and the first turn ends.
    u.app.chat.attach_png(&ctx, "later.png".into(), &png());
    u.app.chat.draft = "mine".into();
    let _ = release.send(());
    finish_turns(&mut u, &second);
    let refs: Vec<Vec<String>> = u
        .app
        .chat
        .entries
        .iter()
        .filter_map(|e| if let Entry::Refs { images, .. } = e { Some(images.clone()).filter(|i| !i.is_empty()) } else { None })
        .collect();
    assert_eq!(refs, [vec!["shot.png".to_string()]], "the queued request went with its screenshot, and only it");
    let wait = std::time::Duration::from_secs(10);
    let _first = bodies.recv_timeout(wait).expect("the first request");
    let queued = bodies.recv_timeout(wait).expect("the queued request");
    assert!(queued.contains("Rebuild this screenshot") && queued.contains("image"), "the model gets the image: {}", &queued[..queued.len().min(400)]);
    let later: Vec<&str> = u.app.chat.images.iter().map(|a| a.name.as_str()).collect();
    assert_eq!((u.app.chat.draft.as_str(), later), ("mine", vec!["later.png"]), "the person's own request is still in the composer");
}

#[test]
fn a_tab_switched_to_during_a_turn_lends_none_of_its_layers_to_the_running_conversation() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    // A model is connected (no request reaches it here).
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone();
    // A turn for this file runs while another tab comes to the front, a layer selected there.
    u.app.chat.running = true;
    u.run("file.new", json!({}));
    let made = u.run("node.create", json!({"type": "frame", "name": "In the other tab", "x": 0, "y": 0, "width": 50, "height": 50}));
    let id = crate::present_tests::id(&made);
    u.run("select.set", json!({"ids": [id.0]}));
    second.frame(&mut u, vec![]);
    assert_eq!(u.app.chat.doc_key, key, "the running turn's conversation still shows");
    // A follow-up typed there is queued for that conversation, without the other tab's layer.
    second.type_text(&mut u, "And a footer");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "queued");
    assert!(u.app.chat.queue[0].mentioned.iter().all(|(l, _)| l.id != id.0), "the other tab's layer doesn't go with it");
}

#[test]
fn asking_in_another_tab_during_a_turn_waits_to_take_the_keyboard() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone();
    u.app.chat.draft = "unsent".into();
    // A turn for this file runs when Ask agent… is picked in another tab of the same window.
    u.app.chat.running = true;
    u.run("file.new", json!({}));
    crate::chat::ask(&mut u.app, None);
    second.frame(&mut u, vec![]);
    // What is typed for the new tab meanwhile goes nowhere, not into the running conversation.
    second.type_text(&mut u, "For the new tab");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.queue.is_empty(), "nothing queued for the running turn's file");
    assert_eq!((u.app.chat.doc_key.clone(), u.app.chat.draft.as_str()), (key.clone(), "unsent"), "its draft as it was");
    // The turn ends: the new tab's conversation shows, its composer ready for it.
    u.app.chat.running = false;
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    assert_ne!(u.app.chat.doc_key, key);
    second.type_text(&mut u, "For the new tab");
    assert_eq!(u.app.chat.draft, "For the new tab");
}

#[test]
fn saving_the_chat_on_screen_during_a_turn_keeps_its_context_at_once_and_its_reply_for_the_copy_unseen() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-held-on-screen-save");
    let chats = dir.join("agent-chats");
    u.app.chat.chats_dir = Some(chats.clone());
    u.frame(vec![]);
    // The model's context of the turns before, with a command-line agent's conversation.
    let key = u.app.chat.doc_key.clone().expect("the file's conversation");
    let original = chats.join(format!("{key}.context.json"));
    let _ = std::fs::write(&original, model_context().to_string());
    let (base, _bodies, release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running, "the turn runs, its reply held");
    // Saved under a name meanwhile: the new name has the model's context at once, so the app can
    // close before the reply comes.
    u.run("file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    second.frame(&mut u, vec![]);
    let saved = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    let copy = chats.join(format!("{}.context.json", crate::chat::slug(&saved)));
    let read = |path: &std::path::Path| serde_json::from_slice::<Value>(&std::fs::read(path).unwrap_or_default()).unwrap_or_default();
    assert!(u.app.chat.running);
    let early = read(&copy);
    assert!(early.to_string().contains("the model's context"), "{early}");
    assert_eq!(early.get("cli_session"), None, "the copy never resumes the original's conversation: {early}");
    // The chat goes back into the panel, which then shows the layers: nothing draws it when the
    // reply comes, and the app could close then. The copy's new command-line conversation is told
    // the reply all the same.
    u.run("agent.window", json!({"on": false}));
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    let _ = release.send(());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let told = |v: &Value| v["cli_seed"].as_str().is_some_and(|s| s.ends_with("Person: Make a pricing card\n\nAgent: Done."));
    let transcript = chats.join(format!("{}.ui.json", crate::chat::slug(&saved)));
    let finished = || std::fs::read_to_string(&transcript).unwrap_or_default().contains("Done.");
    // The app's background pass, which runs whether or not a window draws the chat.
    let ctx = u.ctx.clone();
    while !(told(&read(&copy)) && finished()) && std::time::Instant::now() < deadline {
        crate::chat::background(&mut u.app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let late = read(&copy);
    assert!(told(&late), "{late}");
    assert_eq!(late.get("cli_session"), None);
    assert_eq!(read(&original)["cli_session"], json!("the-original-session"), "the original keeps its own");
    // The copy's transcript has the finished reply, so reopening it shows the whole exchange.
    assert!(!u.app.chat.running, "the turn ended unseen");
    assert!(finished(), "saved with its reply: {}", std::fs::read_to_string(&transcript).unwrap_or_default());
    u.app.chat.entries.clear();
    u.app.chat.doc_key = None;
    u.app.ui.left_tab = LeftTab::Agent;
    u.frame(vec![]);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::Assistant(a) if a.contains("Done."))), "{:?}", u.app.chat.entries);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quitting_just_after_a_turn_ended_unseen_keeps_its_answer() {
    quit_after_an_unseen_turn("chat-quit-unseen", |u| {
        u.app.ui.quit = true;
        let ctx = u.ctx.clone();
        let decision = crate::windows::close_decision(&mut u.app, &ctx);
        assert!(matches!(decision, craft_ui::shell::embed::CloseDecision::Close));
    })
    .expect("a turn and a saved file");
}

#[test]
fn an_exit_that_skips_the_windows_close_keeps_an_unseen_turns_answer() {
    // The system's own Quit goes straight to the app's shutdown, which settles the chat first.
    quit_after_an_unseen_turn("chat-exit-unseen", |u| crate::chat::settle(&mut u.app)).expect("a turn and a saved file");
}

/// A turn whose answer comes while no frame draws its chat, ended by `exit` at once, before any
/// background pass took the answer in: the file's chat keeps it. `None` when the test's turn or
/// file couldn't be set up.
fn quit_after_an_unseen_turn(name: &str, exit: impl FnOnce(&mut Ui)) -> Option<()> {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in(name);
    let chats = dir.join("agent-chats");
    u.app.chat.chats_dir = Some(chats.clone());
    u.frame(vec![]);
    // The model's context of the turns before, with a command-line agent's conversation.
    let before = u.app.chat.doc_key.clone()?;
    let _ = std::fs::write(chats.join(format!("{before}.context.json")), model_context().to_string());
    let (base, _bodies, release) = held_stand_in()?;
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running, "the turn runs, its reply held");
    u.run("file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    second.frame(&mut u, vec![]);
    let saved = u.app.session.ds().ok().and_then(|d| d.path.clone())?;
    let key = crate::chat::slug(&saved);
    // Docked, then the layers shown: the chat was drawn a moment ago, and no frame draws it now.
    u.run("agent.window", json!({"on": false}));
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    // The answer is let through and the app quits at once, the agent perhaps still saving the turn.
    let _ = release.send(());
    exit(&mut u);
    let transcript = std::fs::read_to_string(chats.join(format!("{key}.ui.json"))).unwrap_or_default();
    assert!(transcript.contains("Make a pricing card") && transcript.contains("Done."), "the file's chat keeps the answer: {transcript}");
    // The agent was through with the turn before the app let go: it told the copy the answer.
    let context: Value = serde_json::from_slice(&std::fs::read(chats.join(format!("{key}.context.json"))).unwrap_or_default()).unwrap_or_default();
    assert!(context["cli_seed"].as_str().is_some_and(|s| s.ends_with("Agent: Done.")), "{context}");
    let _ = std::fs::remove_dir_all(&dir);
    Some(())
}

#[test]
fn a_tab_brought_forward_before_the_turn_ends_doesnt_get_what_was_asked_for_another() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone();
    // Ask agent… in a second tab while this file's turn runs, then a third tab comes forward.
    u.app.chat.running = true;
    u.run("file.new", json!({}));
    crate::chat::ask(&mut u.app, None);
    second.frame(&mut u, vec![]);
    u.run("file.new", json!({}));
    let third = u.app.session.ds().expect("the third tab").uid;
    second.frame(&mut u, vec![]);
    // The turn ends: the chat's window shows the third tab's conversation, as the window in front
    // has it, but doesn't take the keyboard for it: what was meant for the second tab can't reach it.
    u.app.chat.running = false;
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    assert_ne!(u.app.chat.doc_key, key);
    assert_eq!(u.app.session.ds().expect("in front").uid, third);
    second.type_text(&mut u, "For the second tab");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.draft.is_empty() && u.app.chat.queue.is_empty(), "nothing typed into the third tab's composer");
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "For the second tab")), "nor sent");
}

#[test]
fn a_file_saved_while_another_files_turn_runs_keeps_its_model_context_at_once() {
    let (mut u, second, other) = two_windows().expect("a second window");
    let dir = chats_in("chat-held-save");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    // The second request (the other file's) runs until the test lets it end.
    let (base, _bodies, release) = held_stand_in_at(2).expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    finish_turns(&mut u, &second);
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, Some("For the other file")));
    assert!(u.app.chat.running, "the other file's turn runs");
    // The main window's file is saved under a name meanwhile; the app could close before the turn
    // ends: its model context is under the new name already.
    u.run("file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    u.frame(vec![]);
    let saved = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    let context = std::fs::read_to_string(dir.join("agent-chats").join(format!("{}.context.json", crate::chat::slug(&saved)))).unwrap_or_default();
    assert!(u.app.chat.running, "the other file's turn still runs");
    assert!(context.contains("Make a pricing card") && context.contains("Done."), "the finished exchange: {context}");
    let _ = release.send(());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while u.app.chat.running && std::time::Instant::now() < deadline {
        draw_chat_in(&mut u, other);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quick_action_asked_where_the_chat_moves_takes_that_files_selection() {
    let (mut u, second, other) = two_windows().expect("a second window");
    let (base, bodies) = crate::chat_tests::stand_in(json!({"data": []})).expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    // The chat's window shows the main window's file while a layer is selected in the other one.
    let picked = crate::windows::as_window(&mut u.app, other, |app| {
        let params = json!({"type": "frame", "name": "Picked over there", "x": 0, "y": 0, "width": 50, "height": 50});
        let id = app.session.execute("node.create", &params).ok()?["id"].as_u64()?;
        app.session.execute("select.set", &json!({"ids": [id]})).ok()?;
        Some(id)
    })
    .flatten()
    .expect("a layer selected in the other file");
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, Some("Make it blue")));
    assert_eq!(popped(&u)["home"], json!(other));
    let refs = u.app.chat.entries.iter().any(|e| matches!(e, Entry::Refs { layers, .. } if layers.iter().any(|l| l.id == picked)));
    assert!(refs, "sent with the other file's selected layer: {:?}", u.app.chat.entries);
    let body = bodies.recv_timeout(std::time::Duration::from_secs(10)).expect("the request");
    assert!(body.contains("Make it blue") && body.contains("Picked over there"), "{body}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while u.app.chat.running && std::time::Instant::now() < deadline {
        draw_chat_in(&mut u, other);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// A stand-in OpenAI-compatible model that refuses the first request and answers "Done." after
/// it, handing each request's body over.
fn failing_once_stand_in() -> Option<(String, std::sync::mpsc::Receiver<String>)> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (bodies, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut failed = false;
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (request, body) = crate::chat_tests::read_request(&stream);
            let (status, kind, reply) = if request.starts_with("GET") {
                ("200 OK", "application/json", json!({"data": []}).to_string())
            } else {
                let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
                if std::mem::replace(&mut failed, true) {
                    let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                    ("200 OK", "text/event-stream", format!("data: {done}\n\ndata: [DONE]\n\n"))
                } else {
                    ("400 Bad Request", "application/json", json!({"error": {"message": "not this time"}}).to_string())
                }
            };
            let _ =
                write!(stream, "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            let _ = stream.flush();
        }
    });
    Some((format!("http://{addr}/v1"), received))
}

#[test]
fn try_again_repeats_the_request_of_the_conversation_on_screen() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-retry");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let (base, bodies) = failing_once_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    // A request with a screenshot fails in this file's conversation...
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    second.type_text(&mut u, "Rebuild this screenshot");
    second.key(&mut u, Key::Enter);
    finish_turns(&mut u, &second);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::Error(_))), "it failed: {:?}", u.app.chat.entries);
    let wait = std::time::Duration::from_secs(10);
    let _failed = bodies.recv_timeout(wait).expect("the failed request");
    // ...then one goes in another tab's.
    u.run("file.new", json!({}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "For the new tab");
    second.key(&mut u, Key::Enter);
    finish_turns(&mut u, &second);
    let _other = bodies.recv_timeout(wait).expect("the other tab's request");
    // Back in the first, with nothing selected now: Try again sends its own request, screenshot and
    // the layer it named all.
    u.run("doc.switch", json!({"index": 0}));
    u.run("select.set", json!({"ids": []}));
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    // A follow-up is half written, with an image of its own, when Try again is clicked.
    u.app.chat.draft = "My follow-up".into();
    u.app.chat.attach_png(&ctx, "mine.png".into(), &png());
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    let at = middle(&tree, "Try again").unwrap_or_else(|| panic!("the failed turn's Try again: {:?}", u.app.chat.entries));
    second.click(&mut u, at);
    finish_turns(&mut u, &second);
    let kept: Vec<&str> = u.app.chat.images.iter().map(|a| a.name.as_str()).collect();
    assert_eq!((u.app.chat.draft.as_str(), kept), ("My follow-up", vec!["mine.png"]), "the follow-up stays in the composer");
    let again = bodies.recv_timeout(wait).expect("the request again");
    assert!(again.contains("Rebuild this screenshot") && !again.contains("For the new tab"), "{}", &again[..again.len().min(400)]);
    let refs: Vec<(Vec<u64>, Vec<String>)> = u
        .app
        .chat
        .entries
        .iter()
        .filter_map(|e| if let Entry::Refs { layers, images, .. } = e { Some((layers.iter().map(|l| l.id).collect(), images.clone())) } else { None })
        .collect();
    assert_eq!(refs.len(), 2, "{:?}", u.app.chat.entries);
    assert!(!refs[0].0.is_empty() && refs[0].1 == ["shot.png"], "the first went with a layer and its screenshot: {refs:?}");
    assert_eq!(refs[1], refs[0], "and Try again with the same ones");
    // The failure before it is answered now: it offers Try again no more.
    second.frame(&mut u, vec![]);
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    assert!(button(&tree, "Try again").is_none(), "an older failure can't repeat the newer request");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_chat_reopened_after_its_request_failed_offers_no_try_again_without_its_screenshot() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    // As a later run reads it back: the request and its screenshot's name, not the screenshot.
    u.app.chat.entries = vec![
        Entry::Refs { layers: Vec::new(), images: vec!["shot.png".into()], skills: Vec::new() },
        Entry::User("Rebuild this screenshot".into()),
        Entry::Error("not this time".into()),
    ];
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    assert!(button(&tree, "Try again").is_none(), "it can't be sent as it went");
    assert!(button(&tree, "Edit").is_some(), "its words can still go back in the box");
}

#[test]
fn a_file_saved_as_another_keeps_its_own_chat_beside_the_new_ones() {
    let mut u = agent_tab();
    let dir = chats_in("chat-save-as");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let (a, b) = (dir.join("a.figcraft"), dir.join("b.figcraft"));
    u.run("file.saveAs", json!({"path": a.to_string_lossy()}));
    u.frame(vec![]);
    u.app.chat.entries = vec![Entry::User("Make a pricing card".into()), Entry::Assistant("Done: one card.".into())];
    // Saved as another file, which goes on with the conversation, and holds a request for later.
    u.run("file.saveAs", json!({"path": b.to_string_lossy()}));
    u.frame(vec![]);
    let b_key = u.app.chat.doc_key.clone();
    assert_eq!(u.app.chat.entries.len(), 2);
    u.app.chat.queue.push("Then a footer".into());
    u.app.chat.turn_failed = true;

    // The first file opened again beside it: its own conversation, as it was, and not the request.
    u.run("file.open", json!({"path": a.to_string_lossy()}));
    u.frame(vec![]);
    assert_ne!(u.app.chat.doc_key, b_key, "the first file's own chat");
    assert_eq!(u.app.chat.entries.len(), 2, "its history");
    assert!(u.app.chat.queue.is_empty(), "the request held for the other file isn't there");

    // Back to the other file: its request; after New chat, the conversation it went on with is in
    // its history.
    let index = u.app.session.docs.iter().position(|d| d.path.as_deref().is_some_and(|p| p.ends_with("b.figcraft"))).expect("the other file");
    u.run("doc.switch", json!({"index": index}));
    u.frame(vec![]);
    assert_eq!(u.app.chat.doc_key, b_key);
    assert_eq!(u.app.chat.queue.len(), 1, "its request");
    u.app.chat.queue.clear();
    u.app.chat.new_conversation();
    u.app.chat.list_conversations();
    assert!(u.app.chat.past.iter().any(|p| !p.current && p.title == "Make a pricing card"), "in its history");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_branch_tab_opened_again_finds_its_chat() {
    let mut u = agent_tab();
    let dir = chats_in("chat-branch");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    u.run("file.saveAs", json!({"path": dir.join("main.figcraft").to_string_lossy()}));
    u.frame(vec![]);
    let made = u.run("branch.create", json!({"name": "Explore"}));
    let branch = made["id"].as_str().expect("a branch").to_string();
    u.frame(vec![]);
    let key = u.app.chat.doc_key.clone();
    u.app.chat.entries = vec![Entry::User("On the branch".into()), Entry::Assistant("Done.".into())];
    // Closed, then opened again from its file, as the next session opens it: another open document.
    let index = u.app.session.active;
    u.run("file.close", json!({"index": index, "force": true}));
    u.frame(vec![]);
    assert_ne!(u.app.chat.doc_key, key, "the file's own chat");
    u.run("branch.open", json!({"id": branch}));
    u.frame(vec![]);
    assert_eq!(u.app.chat.doc_key, key, "the branch's chat");
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "On the branch")), "with its history");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A conversation file holding `entries`, as the chat writes one.
fn write_chat(path: &std::path::Path, entries: &[Entry]) {
    let file = json!({"version": 1, "entries": serde_json::to_value(entries).unwrap_or_default()});
    let _ = std::fs::write(path, file.to_string());
}

#[test]
fn a_file_opened_and_saved_under_a_new_name_with_no_frame_between_takes_its_chat_along() {
    let (mut u, ..) = setup();
    u.app.ui.left_tab = LeftTab::File;
    let dir = chats_in("chat-reopened-save");
    let chats = dir.join("agent-chats");
    u.app.chat.ensure_loaded(None);
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("file.saveAs", json!({"path": dir.join("first.figcraft").to_string_lossy()}));
    let first = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    let index = u.app.session.active;
    u.run("file.close", json!({"index": index, "force": true}));
    // The file has a chat from an earlier session.
    write_chat(
        &chats.join(format!("{}.ui.json", crate::chat::slug(&first))),
        &[Entry::User("Make a pricing card".into()), Entry::Assistant("Done.".into())],
    );
    let _ = std::fs::write(chats.join(format!("{}.context.json", crate::chat::slug(&first))), model_context().to_string());
    // Automation opens it and saves it under a new name, with no frame between the two and none
    // before the save is answered.
    let ctx = u.ctx.clone();
    let execute = |u: &mut Ui, command: &str, params: Value| {
        crate::control::handle(&mut u.app, &ctx, "engine.execute", &json!({"command": command, "params": params})).expect(command);
    };
    execute(&mut u, "file.open", json!({"path": first}));
    execute(&mut u, "file.saveAs", json!({"path": dir.join("second.figcraft").to_string_lossy()}));
    let second = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved again");
    let new = crate::chat::slug(&second);
    assert!(
        std::fs::read_to_string(chats.join(format!("{new}.ui.json"))).unwrap_or_default().contains("Make a pricing card"),
        "kept under the new name when the save is answered"
    );
    assert!(chats.join(format!("{new}.context.json")).exists(), "with the model's context");
    // Shown now, under its new name.
    u.app.ui.left_tab = LeftTab::Agent;
    u.app.ui.left_collapsed = false;
    u.frame(vec![]);
    assert_eq!(u.app.chat.doc_key.as_deref(), Some(new.as_str()));
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Make a pricing card")), "{:?}", u.app.chat.entries);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_saved_to_a_new_path_in_the_background_takes_its_chat_along_before_the_answer() {
    let (mut u, ..) = setup();
    u.app.ui.left_tab = LeftTab::File;
    let dir = chats_in("chat-background-save");
    let chats = dir.join("agent-chats");
    u.app.chat.ensure_loaded(None);
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("file.saveAs", json!({"path": dir.join("first.figcraft").to_string_lossy()}));
    let first = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    write_chat(&chats.join(format!("{}.ui.json", crate::chat::slug(&first))), &[Entry::User("Make a pricing card".into())]);
    // Automation saves it under a new path: written on a worker, committed when it is done, and
    // answered then, with no frame in between.
    let target = dir.join("second.figcraft");
    let (reply, answers) = std::sync::mpsc::channel();
    let request = crate::control::ControlRequest {
        roots: None,
        id: json!(1),
        method: "engine.execute".into(),
        params: json!({"command": "file.save", "params": {"path": target.to_string_lossy()}}),
        reply,
        state: Default::default(),
    };
    let ctx = u.ctx.clone();
    assert!(crate::control_async::try_dispatch(&mut u.app, &ctx, request).is_none(), "saved on a worker");
    crate::control_async::finish_saves(&mut u.app);
    let answer = answers.try_recv().expect("answered");
    assert!(answer.result.is_ok(), "{:?}", answer.result);
    let second = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved again");
    assert_ne!(second, first, "under the new path");
    let new = crate::chat::slug(&second);
    assert!(
        std::fs::read_to_string(chats.join(format!("{new}.ui.json"))).unwrap_or_default().contains("Make a pricing card"),
        "kept under the new path when the save is answered"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_branch_chat_an_earlier_version_kept_by_its_name_is_offered_in_its_history_never_attached() {
    let mut u = agent_tab();
    let dir = chats_in("chat-branch-legacy");
    let chats = dir.join("agent-chats");
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("file.saveAs", json!({"path": dir.join("main.figcraft").to_string_lossy()}));
    u.frame(vec![]);
    u.run("branch.create", json!({"name": "Explore"}));
    u.frame(vec![]);
    // Where an earlier version kept the branch's chat: under its name, which another file may share.
    let name = u.app.session.ds().map(|d| d.doc.name.clone()).expect("the branch");
    let legacy = crate::chat::slug(&format!("untitled:{name}"));
    write_chat(&chats.join(format!("{legacy}.ui.json")), &[Entry::User("Earlier on the branch".into()), Entry::Assistant("Done.".into())]);
    let shared = chats.join(format!("{legacy}.context.json"));
    let _ = std::fs::write(&shared, model_context().to_string());
    u.app.chat.entries.clear();
    u.frame(vec![]);
    let earlier = |u: &Ui| u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Earlier on the branch"));
    assert!(!earlier(&u), "not attached by itself");
    assert_ne!(u.app.chat.doc_key.as_deref(), Some(legacy.as_str()));
    // The person picks it from the history.
    u.app.chat.list_conversations();
    let found = u.app.chat.past.iter().find(|p| p.title == "Earlier on the branch").map(|p| p.key.clone());
    assert_eq!(found.as_deref(), Some(legacy.as_str()), "offered in the history: {:?}", u.app.chat.past.iter().map(|p| &p.title).collect::<Vec<_>>());
    u.app.chat.switch_conversation(legacy.clone());
    assert!(earlier(&u), "{:?}", u.app.chat.entries);
    // Picked, it goes on as a chat of the branch's own: another file of that name can pick the
    // one kept by the name too, and never writes to or resumes this one.
    u.app.chat.list_conversations();
    let own = u.app.chat.past.iter().find(|p| p.current).map(|p| p.key.clone()).expect("the current chat");
    assert_ne!(own, legacy, "a copy, not the shared one");
    let read = |key: &str| {
        serde_json::from_slice::<Value>(&std::fs::read(chats.join(format!("{key}.context.json"))).unwrap_or_default()).unwrap_or_default()
    };
    let copied = read(&own);
    assert_eq!(copied["usage"]["input"], json!(7), "with the model's context: {copied}");
    assert_eq!(copied.get("cli_session"), None, "never the shared command-line conversation: {copied}");
    // Deleting it leaves the one kept by the name for the others.
    u.app.chat.delete_conversation(&own);
    assert!(chats.join(format!("{legacy}.ui.json")).exists() && shared.exists(), "kept for the other files");
    assert_eq!(read(&legacy)["cli_session"], json!("the-original-session"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_earlier_chat_that_cant_be_copied_leaves_the_chat_on_screen_as_it_was() {
    let mut u = agent_tab();
    let dir = chats_in("chat-branch-legacy-gone");
    let chats = dir.join("agent-chats");
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("file.saveAs", json!({"path": dir.join("main.figcraft").to_string_lossy()}));
    u.frame(vec![]);
    u.run("branch.create", json!({"name": "Explore"}));
    u.frame(vec![]);
    let name = u.app.session.ds().map(|d| d.doc.name.clone()).expect("the branch");
    let legacy = crate::chat::slug(&format!("untitled:{name}"));
    write_chat(&chats.join(format!("{legacy}.ui.json")), &[Entry::User("Earlier on the branch".into())]);
    u.app.chat.list_conversations();
    assert!(u.app.chat.past.iter().any(|p| p.key == legacy), "offered in the history");
    // The branch's own chat, with a request held, when the earlier one is picked and can't be read.
    u.app.chat.entries = vec![Entry::User("Now on the branch".into())];
    u.app.chat.queue.push("Then a footer".into());
    let _ = std::fs::remove_file(chats.join(format!("{legacy}.ui.json")));
    u.app.chat.switch_conversation(legacy);
    assert!(u.app.chat.error.is_some(), "says why");
    assert!(matches!(u.app.chat.entries.as_slice(), [Entry::User(t)] if t == "Now on the branch"), "{:?}", u.app.chat.entries);
    assert_eq!(u.app.chat.queue.iter().map(|q| q.draft.as_str()).collect::<Vec<_>>(), ["Then a footer"], "its request still held");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_turn_asked_with_no_file_left_in_the_chats_window_touches_no_other_windows_file() {
    let (mut u, second, other) = two_windows().expect("a second window");
    let dir = chats_in("chat-owner-closed");
    let chats = dir.join("agent-chats");
    u.app.chat.chats_dir = Some(chats.clone());
    let base = edits_once().expect("stand-in");
    connect(&mut u, &base);
    // The other window's file has a chat of its own and a layer selected.
    let other_file = u.app.windows.list.iter().find(|w| w.id == other).and_then(|w| w.docs.first().copied()).expect("its file");
    let other_path = u.app.session.docs.iter().find(|d| d.uid == other_file).and_then(|d| d.path.clone()).expect("saved");
    write_chat(&chats.join(format!("{}.ui.json", crate::chat::slug(&other_path))), &[Entry::User("In the other file".into())]);
    crate::windows::as_window(&mut u.app, other, |app| {
        let made = app.session.execute("node.create", &json!({"type": "frame", "name": "Other card", "x": 0, "y": 0, "width": 50, "height": 50}));
        let id = made.ok().and_then(|v| v["id"].as_u64());
        let _ = app.session.execute("select.set", &json!({"ids": [id]}));
    });
    // The main window's own selected layer shows in the chat's window.
    let made = u.run("node.create", json!({"type": "frame", "name": "Own card", "x": 0, "y": 0, "width": 50, "height": 50}));
    u.run("select.set", json!({"ids": [crate::present_tests::id(&made).0]}));
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    assert_eq!(popped(&u)["home"], json!(0));
    let tree = |second: &Second| second.tree().nodes.into_iter().map(|(_, n)| n).collect::<Vec<Node>>();
    assert!(button(&tree(&second), "Leave Own card out of the request").is_some(), "the chat's window offers its file's selection");
    // The main window's last tab closes; the other window still has its file open.
    let index = u.app.session.docs.iter().position(|d| u.app.windows.of(d.uid) == 0).expect("the main window's file");
    u.run("file.close", json!({"index": index, "force": true}));
    u.frame(vec![]);
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    // Neither the other file's conversation nor its selection, nor a rename of its layers.
    let nodes = tree(&second);
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "In the other file")), "{:?}", u.app.chat.entries);
    assert!(button(&nodes, "Leave Other card out of the request").is_none(), "the other file's selection isn't offered");
    assert!(button(&nodes, "Rename the layers from their content").is_none(), "nor renaming its layers");
    second.type_text(&mut u, "Add a frame");
    second.key(&mut u, Key::Enter);
    assert!(!u.app.chat.running, "no turn starts");
    assert_eq!(u.app.chat.error.as_deref(), Some("Open a file in this window to ask the agent about it."));
    std::thread::sleep(std::time::Duration::from_millis(200));
    second.frame(&mut u, vec![]);
    assert!(!has_layer(&u, other_file, EDIT_NAME), "the other window's file is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_follow_up_queued_behind_a_turn_that_ended_unseen_goes_before_ask_agent_in_another_tab() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let (base, bodies, release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    second.type_text(&mut u, "Then a footer");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "a follow-up queued");
    // The chat goes back into the panel, which shows the layers: no frame draws it when the turn
    // ends, and the app's background pass takes the answer in.
    u.run("agent.window", json!({"on": false}));
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    let _ = release.send(());
    let ctx = u.ctx.clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while u.app.chat.running && std::time::Instant::now() < deadline {
        crate::chat::background(&mut u.app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!u.app.chat.running, "the turn ended unseen");
    // Ask agent… in another tab before the chat draws again.
    u.run("file.new", json!({}));
    crate::chat::ask(&mut u.app, Some("Add a frame"));
    let asked = |u: &Ui| u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while (u.app.chat.running || !asked(&u)) && std::time::Instant::now() < deadline {
        u.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let wait = std::time::Duration::from_secs(10);
    let sent: Vec<String> = (0..3).map(|_| bodies.recv_timeout(wait).expect("a request")).collect();
    assert!(
        sent[1].contains("Then a footer") && sent[1].contains("Make a pricing card") && !sent[1].contains("Add a frame"),
        "the follow-up goes first, in its own conversation: {}",
        &sent[1][..sent[1].len().min(400)]
    );
    assert!(sent[2].contains("Add a frame") && !sent[2].contains("Then a footer"), "then the other tab's request, in its own");
}

#[test]
fn a_request_waiting_for_a_closed_file_is_let_go_and_not_back_when_it_opens_again() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-parked-closed");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let path = dir.join("a.figcraft");
    u.run("file.saveAs", json!({"path": path.to_string_lossy()}));
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let first = u.app.session.ds().expect("a file").uid;
    // A request with a screenshot queued behind a turn of this file, which then failed.
    u.app.chat.running = true;
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    second.type_text(&mut u, "Rebuild this screenshot");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "queued");
    (u.app.chat.running, u.app.chat.turn_failed) = (false, true);
    // Another tab comes forward: the request waits for its file.
    u.run("file.new", json!({}));
    second.frame(&mut u, vec![]);
    assert!(u.app.chat.queue.is_empty());
    assert!(u.app.chat.kept_for().contains(&first), "it waits for its file");
    // That file closes: nothing is kept for it, and opened again it has no request waiting.
    let index = u.app.session.docs.iter().position(|d| d.uid == first).expect("open");
    u.run("file.close", json!({"index": index, "force": true}));
    second.frame(&mut u, vec![]);
    assert!(!u.app.chat.kept_for().contains(&first), "let go with its file");
    u.run("file.open", json!({"path": path.to_string_lossy()}));
    second.frame(&mut u, vec![]);
    assert!(u.app.chat.queue.is_empty(), "the old request doesn't come back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_follow_up_queued_behind_a_turn_that_ended_unseen_goes_before_ask_agent_in_another_window() {
    let (mut u, _second, other) = two_windows().expect("a second window");
    let (base, bodies, release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    let file = u.app.session.ds().expect("the main window's file").uid;
    // In the main window's side panel: a turn, and a follow-up queued behind it.
    u.app.windows.focused = 0;
    crate::chat::ask(&mut u.app, Some("Make a pricing card"));
    crate::chat::ask(&mut u.app, Some("Then a footer"));
    assert_eq!(u.app.chat.queue.len(), 1, "a follow-up queued");
    // The panel shows the layers: the app's background pass takes the turn's end in.
    u.app.ui.left_tab = LeftTab::File;
    u.frame(vec![]);
    let _ = release.send(());
    let ctx = u.ctx.clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while u.app.chat.running && std::time::Instant::now() < deadline {
        crate::chat::background(&mut u.app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!u.app.chat.running, "the turn ended unseen");
    // Ask agent… in the other window, now in front.
    u.app.windows.focused = other;
    crate::windows::as_window(&mut u.app, other, |app| crate::chat::ask(app, Some("Add a frame")));
    let wait = std::time::Duration::from_secs(10);
    let _first = bodies.recv_timeout(wait).expect("the first request");
    let next = bodies.recv_timeout(wait).expect("the follow-up goes at once");
    assert!(next.contains("Then a footer") && !next.contains("Add a frame"), "the follow-up goes first: {}", &next[..next.len().min(400)]);
    assert_eq!((u.app.chat.window, u.app.chat.document), (Some(0), Some(file)), "in the file it was typed for");
    assert_eq!(u.app.windows.focused, other, "the other window stays in front");
}

#[test]
fn a_request_queued_in_a_file_closed_and_opened_again_between_frames_doesnt_go() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-queue-reopened");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let path = dir.join("a.figcraft");
    u.run("file.saveAs", json!({"path": path.to_string_lossy()}));
    connect(&mut u, "http://127.0.0.1:9/v1");
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let first = u.app.session.ds().expect("a file").uid;
    // A request with a screenshot queued behind a turn of this file, which then ends.
    u.app.chat.running = true;
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    second.type_text(&mut u, "Rebuild this screenshot");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "queued");
    u.app.chat.running = false;
    // The file closes and opens again with no frame between.
    let index = u.app.session.active;
    u.app.session.execute("file.close", &json!({"index": index, "force": true})).expect("closed");
    u.app.session.execute("file.open", &json!({"path": path.to_string_lossy()})).expect("opened");
    u.app.handle_ui_requests();
    second.frame(&mut u, vec![]);
    u.frame(vec![]);
    let sent = u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Rebuild this screenshot"));
    assert!(!sent && u.app.chat.queue.is_empty(), "the closed tab's request doesn't go from the reopened one");
    assert!(!u.app.chat.kept_for().contains(&first), "let go with its file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn home_in_the_chats_window_hides_its_files_selection_from_the_chat() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    connect(&mut u, "http://127.0.0.1:9/v1");
    let made = u.run("node.create", json!({"type": "frame", "name": "Own card", "x": 0, "y": 0, "width": 50, "height": 50}));
    u.run("select.set", json!({"ids": [crate::present_tests::id(&made).0]}));
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let tree = |second: &Second| second.tree().nodes.into_iter().map(|(_, n)| n).collect::<Vec<Node>>();
    let (chip, rename) = ("Leave Own card out of the request", "Rename the layers from their content");
    let nodes = tree(&second);
    assert!(button(&nodes, chip).is_some() && button(&nodes, rename).is_some(), "offered with the file in front");
    // Home comes to the front; the file stays open behind it.
    u.app.ui.home = true;
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    let nodes = tree(&second);
    assert!(button(&nodes, chip).is_none(), "its selection isn't offered");
    assert!(button(&nodes, rename).is_none(), "nor renaming its layers");
}

#[test]
fn a_closed_files_last_request_is_let_go() {
    let mut u = agent_tab();
    connect(&mut u, "http://127.0.0.1:9/v1");
    let first = u.app.session.ds().expect("a file").uid;
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "shot.png".into(), &png());
    crate::chat::ask(&mut u.app, Some("Rebuild this screenshot"));
    assert!(u.app.chat.kept_for().contains(&first), "kept for Try again");
    u.run("file.new", json!({}));
    let index = u.app.session.docs.iter().position(|d| d.uid == first).expect("open");
    u.run("file.close", json!({"index": index, "force": true}));
    u.frame(vec![]);
    assert!(!u.app.chat.kept_for().contains(&first), "its images go with the file");
}

#[test]
fn closing_the_window_and_the_apps_shutdown_wait_for_the_agent_once_between_them() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    // The model holds its answer for longer than quitting waits.
    let (base, _bodies, _release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running);
    let started = std::time::Instant::now();
    crate::chat::settle(&mut u.app);
    crate::chat::settle(&mut u.app);
    assert!(started.elapsed() < crate::chat::SETTLE_LIMIT * 2, "waited once: {:?}", started.elapsed());
}

#[test]
fn a_follow_up_queued_in_one_tab_goes_in_its_file_before_asking_in_another_tab_takes_the_chat() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let (base, bodies, release) = held_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    let key = u.app.chat.doc_key.clone();
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    assert!(u.app.chat.running);
    second.type_text(&mut u, "Then a footer");
    second.key(&mut u, Key::Enter);
    assert_eq!(u.app.chat.queue.len(), 1, "a follow-up queued");
    // Ask agent… in another tab of the same window while the turn runs, then the turn ends.
    u.run("file.new", json!({}));
    crate::chat::ask(&mut u.app, Some("Add a frame"));
    let _ = release.send(());
    let asked = |u: &Ui| u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while (u.app.chat.running || !asked(&u)) && std::time::Instant::now() < deadline {
        second.frame(&mut u, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(asked(&u) && !u.app.chat.running, "{:?}", u.app.chat.entries);
    assert_ne!(u.app.chat.doc_key, key, "the other tab's conversation shows");
    let wait = std::time::Duration::from_secs(10);
    let sent: Vec<String> = (0..3).map(|_| bodies.recv_timeout(wait).expect("a request")).collect();
    assert!(
        sent[1].contains("Then a footer") && sent[1].contains("Make a pricing card") && !sent[1].contains("Add a frame"),
        "the follow-up goes first, in its own conversation: {}",
        &sent[1][..sent[1].len().min(400)]
    );
    assert!(sent[2].contains("Add a frame") && !sent[2].contains("Then a footer"), "then the other tab's request, in its own");
}

#[test]
fn a_layer_left_out_in_one_file_is_offered_in_another_with_the_same_id() {
    fn select_new_card(u: &mut Ui) -> u64 {
        let made = u.run("node.create", json!({"type": "frame", "name": "Card", "x": 0, "y": 0, "width": 50, "height": 50}));
        let id = crate::present_tests::id(&made);
        u.run("select.set", json!({"ids": [id.0]}));
        id.0
    }
    let leave_out = "Leave Card out of the request";
    let mut u = agent_tab();
    // Two files, each with its own layer of the same id selected.
    u.run("file.new", json!({}));
    let first = u.app.session.active;
    let a = select_new_card(&mut u);
    u.run("file.new", json!({}));
    let other = u.app.session.active;
    let b = select_new_card(&mut u);
    assert_eq!(a, b, "the two files' layers share an id");
    // Left out of the first file's request...
    u.run("doc.switch", json!({"index": first}));
    let at = middle(&main_tree(&mut u), leave_out).expect("the selected layer's chip");
    click_main(&mut u, at);
    assert!(button(&main_tree(&mut u), leave_out).is_none(), "left out of the request");
    // ...the other file's layer still goes with its own.
    u.run("doc.switch", json!({"index": other}));
    assert!(button(&main_tree(&mut u), leave_out).is_some(), "offered with the other file's request");
}

#[test]
fn a_closed_files_composer_is_let_go() {
    let mut u = agent_tab();
    let first = u.app.session.ds().expect("a file").uid;
    u.app.chat.draft = "For the first file".into();
    u.run("file.new", json!({}));
    u.frame(vec![]);
    assert!(u.app.chat.kept_for().contains(&first), "its draft waits for it");
    let index = u.app.session.docs.iter().position(|d| d.uid == first).expect("open");
    u.run("file.close", json!({"index": index, "force": true}));
    u.frame(vec![]);
    assert!(!u.app.chat.kept_for().contains(&first), "nothing kept for a file no longer open");
}

#[test]
fn a_file_closed_while_saved_to_a_new_path_in_the_background_takes_its_chat_along() {
    let (mut u, ..) = setup();
    u.app.ui.left_tab = LeftTab::File;
    let dir = chats_in("chat-background-save-closed");
    let chats = dir.join("agent-chats");
    u.app.chat.ensure_loaded(None);
    u.app.chat.chats_dir = Some(chats.clone());
    u.run("file.saveAs", json!({"path": dir.join("first.figcraft").to_string_lossy()}));
    let first = u.app.session.ds().ok().and_then(|d| d.path.clone()).expect("saved");
    write_chat(&chats.join(format!("{}.ui.json", crate::chat::slug(&first))), &[Entry::User("Make a pricing card".into())]);
    // Saved under a new path on a worker; the tab closes once the file is written, before the save
    // is answered.
    let target = dir.join("second.figcraft");
    let (reply, answers) = std::sync::mpsc::channel();
    let request = crate::control::ControlRequest {
        roots: None,
        id: json!(1),
        method: "engine.execute".into(),
        params: json!({"command": "file.save", "params": {"path": target.to_string_lossy()}}),
        reply,
        state: Default::default(),
    };
    let ctx = u.ctx.clone();
    assert!(crate::control_async::try_dispatch(&mut u.app, &ctx, request).is_none(), "saved on a worker");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !target.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let index = u.app.session.active;
    u.run("file.close", json!({"index": index, "force": true}));
    crate::control_async::finish_saves(&mut u.app);
    let answer = answers.try_recv().expect("answered");
    assert!(answer.result.is_ok(), "{:?}", answer.result);
    // Opened again from its new path: its chat is there.
    u.run("file.open", json!({"path": target.to_string_lossy()}));
    u.app.ui.left_tab = LeftTab::Agent;
    u.app.ui.left_collapsed = false;
    u.frame(vec![]);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Make a pricing card")), "{:?}", u.app.chat.entries);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn try_again_builds_as_many_versions_as_the_request_asked_for() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let (base, bodies) = failing_once_stand_in().expect("stand-in");
    connect(&mut u, &base);
    u.app.chat.agents.variants = 2;
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    second.type_text(&mut u, "Make a pricing card");
    second.key(&mut u, Key::Enter);
    finish_turns(&mut u, &second);
    let wait = std::time::Duration::from_secs(10);
    let versions = "Build 2 versions";
    let failed = bodies.recv_timeout(wait).expect("the failed request");
    assert!(failed.contains(versions), "{}", &failed[..failed.len().min(400)]);
    // Versions is set to one before Try again.
    u.app.chat.agents.variants = 1;
    second.frame(&mut u, vec![]);
    let tree: Vec<Node> = second.tree().nodes.into_iter().map(|(_, n)| n).collect();
    let at = middle(&tree, "Try again").unwrap_or_else(|| panic!("Try again: {:?}", u.app.chat.entries));
    second.click(&mut u, at);
    finish_turns(&mut u, &second);
    let again = bodies.recv_timeout(wait).expect("the request again");
    let asked = again.rfind("Make a pricing card").map_or("", |i| &again[i..]);
    assert!(asked.contains(versions), "asked for as many versions as it went with: {}", &again[..again.len().min(400)]);
}

#[test]
fn a_file_saved_as_another_tells_the_copys_conversation_its_pages_again() {
    let mut u = agent_tab();
    let second = Second::install(&u);
    let dir = chats_in("chat-save-as-pages");
    u.app.chat.chats_dir = Some(dir.join("agent-chats"));
    let (base, bodies) = crate::chat_tests::stand_in(json!({"data": []})).expect("stand-in");
    connect(&mut u, &base);
    u.run("agent.window", json!({"on": true}));
    second.frame(&mut u, vec![]);
    for (i, words) in ["Make a pricing card", "Now a footer", "And a header"].into_iter().enumerate() {
        if i == 2 {
            u.run("file.saveAs", json!({"path": dir.join("copy.figcraft").to_string_lossy()}));
            second.frame(&mut u, vec![]);
        }
        second.type_text(&mut u, words);
        second.key(&mut u, Key::Enter);
        finish_turns(&mut u, &second);
    }
    let wait = std::time::Duration::from_secs(10);
    let sent: Vec<String> = (0..3).map(|_| bodies.recv_timeout(wait).expect("a request")).collect();
    let pages = |s: &str| s.matches("The file's pages").count();
    assert!(pages(&sent[0]) > 0);
    assert!(pages(&sent[1]) <= pages(&sent[0]), "not told again while they are the same");
    assert!(pages(&sent[2]) > pages(&sent[1]), "told again once the copy's conversation starts");
    let _ = std::fs::remove_dir_all(&dir);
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
