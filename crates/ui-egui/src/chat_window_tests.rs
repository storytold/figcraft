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
    assert!(crate::menus::browser_lacks("agent.window"));
    let found = crate::menus::command_sections("chat in a new window").iter().any(|(_, rows)| rows.iter().any(|r| r.key == "command:agent.window"));
    assert_eq!(found, cfg!(not(target_arch = "wasm32")));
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
    let _ = std::fs::write(chats.join(format!("{key}.context.json")), "[\"the model's context\"]");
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
    assert_eq!(u.app.chat.queue, ["Then a footer"], "its queue");
    assert_eq!((u.app.chat.draft.as_str(), u.app.chat.images.len()), ("unsent", 1), "the draft and its image are still in the composer");
    let context = std::fs::read_to_string(chats.join(format!("{now}.context.json"))).unwrap_or_default();
    assert!(context.contains("the model's context"), "the model's context goes on: {context:?}");
    let _ = std::fs::remove_dir_all(&dir);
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
    assert_eq!(popped(&u)["home"], json!(other), "the chat's window works in that file from now on");
    assert!(u.app.chat.queue.is_empty(), "not queued behind the running turn's conversation");
    assert_eq!(
        (u.app.chat.doc_key.clone(), u.app.chat.draft.as_str()),
        (key.clone(), "unsent"),
        "the running conversation and its draft as they were"
    );

    // The turn ends: the chat's window, drawn in the other window's frames now, sends the request
    // in that file's conversation, acting on that file.
    u.app.chat.running = false;
    draw_chat_in(&mut u, other);
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(t) if t == "Add a frame")), "sent in that file's conversation");
    assert_ne!(u.app.chat.doc_key, key);
    assert_eq!((u.app.chat.window, u.app.chat.document), (Some(other), Some(other_file)), "its tool calls act on the file it was asked in");
    assert_ne!(u.app.chat.document, Some(file));
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::Refs { images, .. } if !images.is_empty())), "sent without the person's image");
    assert_eq!((u.app.chat.draft.as_str(), u.app.chat.images.len()), ("my own", 1), "the person's draft and image are still in its composer");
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
