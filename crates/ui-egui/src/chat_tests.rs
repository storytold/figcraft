//! The chat panel's own behaviour: how worker events become the conversation, and that a tool
//! call really becomes a control request whose answer reaches the agent thread.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::chat::{Chat, Entry, ToolState};
use crate::control::ControlReply;
use figcraft_agent::ChatEvent;

#[test]
fn streamed_text_and_tool_cards_fold_into_the_conversation() {
    let mut chat = Chat::default();
    chat.apply(ChatEvent::Text("Hel".into()));
    chat.apply(ChatEvent::Text("lo".into()));
    chat.apply(ChatEvent::ToolStart { id: "t1".into(), name: "run_command".into(), args: json!({"command": "frame.create"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t1".into(),
        name: "run_command".into(),
        ok: true,
        title: "frame.create".into(),
        text: "created frame 12".into(),
    });
    assert_eq!(chat.entries.len(), 2, "one message, one card");
    match &chat.entries[0] {
        Entry::Assistant(text) => assert_eq!(text, "Hello"),
        _ => panic!("the streamed text is one assistant message"),
    }
    match &chat.entries[1] {
        Entry::Tool { title, summary, state, .. } => {
            assert_eq!(title, "frame.create");
            assert_eq!(summary, "created frame 12");
            assert_eq!(*state, ToolState::Ok);
        }
        _ => panic!("a tool call is a card"),
    }
}

#[test]
fn a_failed_tool_turns_its_card_red_and_the_turn_ends_on_done() {
    let mut chat = Chat::default();
    chat.running = true;
    chat.apply(ChatEvent::ToolStart { id: "t1".into(), name: "save_file".into(), args: json!({}) });
    chat.apply(ChatEvent::ToolEnd { id: "t1".into(), name: "save_file".into(), ok: false, title: "save_file".into(), text: "denied".into() });
    chat.apply(ChatEvent::Done { stopped: true });
    assert!(!chat.running, "Done ends the turn");
    match &chat.entries[0] {
        Entry::Tool { state, .. } => assert_eq!(*state, ToolState::Failed),
        _ => panic!("a tool call is a card"),
    }
    assert!(chat.entries.iter().any(|e| matches!(e, Entry::Note(n) if n == "Stopped.")));
}

#[test]
fn a_tool_call_becomes_a_control_request_and_its_answer_comes_back() {
    let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", Arc::new(|| {}));
    let mut chat = Chat::default();
    chat.bridge = Some(bridge);

    let agent = std::thread::spawn(move || remote.request("engine.execute", json!({"command": "frame.create"})));

    // Wait for the call to cross the channel (a short bounded wait, not a timing assertion).
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut requests = Vec::new();
    while requests.is_empty() && Instant::now() < deadline {
        requests = chat.take_bridge_calls(None);
        if requests.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(requests.len(), 1, "one tool call, one control request");
    assert_eq!(requests[0].method, "engine.execute");
    assert_eq!(requests[0].params["agent"], "Test Agent", "commands run as the agent");

    let request = requests.remove(0);
    request.reply.send(ControlReply { id: json!(0), result: Ok(json!({"id": 3})) }).expect("the UI answers the call");
    chat.pump();

    let answer = agent.join().expect("the agent thread finished");
    assert_eq!(answer, Ok(json!({"id": 3})));
}

#[test]
fn conversations_are_saved_per_document_and_do_not_share_a_slug() {
    let dir = std::env::temp_dir().join(format!("figcraft-chat-ui-{}", std::process::id()));
    let mut chat = Chat::default();
    chat.chats_dir = Some(dir.clone());
    chat.doc_key = Some(crate::chat::slug("/work/a.figcraft"));
    chat.entries.push(Entry::User("first".into()));
    chat.save_entries();
    let other = crate::chat::slug("/work/b.figcraft");
    assert_ne!(chat.doc_key.as_deref(), Some(other.as_str()), "two files, two conversations");
    let mut again = Chat::default();
    again.chats_dir = Some(dir.clone());
    again.doc_key = chat.doc_key.clone();
    again.entries = again.load_entries();
    assert_eq!(again.entries.len(), 1, "the conversation comes back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn more_than_one_variant_asks_for_side_by_side_frames() {
    let text = crate::chat::variant_instruction(3);
    assert!(text.contains("3 versions"), "{text}");
    assert!(text.contains("96 px"), "each version has its own frame");
}

#[test]
fn the_usage_line_shows_a_cost_only_when_prices_are_filled_in() {
    let mut chat = Chat::default();
    chat.usage = figcraft_agent::Usage { input: 1_000_000, output: 0 };
    chat.agents.providers.push(figcraft_agent::Provider::new("p", figcraft_agent::ApiKind::OpenAiCompletions, "https://x.test/v1"));
    chat.agents.active = 0;
    assert!(chat.usage_line().contains("1000000 in"), "{}", chat.usage_line());
    assert!(!chat.usage_line().contains('$'), "no price, no estimate");
    chat.agents.providers[0].price_in = 3.0;
    assert!(chat.usage_line().contains("$3.0000"), "{}", chat.usage_line());
}

#[test]
fn the_permission_card_names_the_path_it_would_write() {
    assert_eq!(crate::chat::approval_detail(&json!({"path": "/work/out.png"})), "path: /work/out.png");
    assert_eq!(crate::chat::approval_detail(&json!({"command": "file.save"})), "command: file.save");
    assert_eq!(crate::chat::approval_detail(&json!({})), "");
}

#[test]
fn a_new_chat_keeps_the_last_one_in_the_history_and_it_opens_again() {
    let dir = std::env::temp_dir().join(format!("figcraft-chat-history-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut chat = Chat::default();
    chat.chats_dir = Some(dir.clone());
    chat.doc_key = Some(crate::chat::slug("/work/b.figcraft"));
    chat.entries.push(Entry::User("first request".into()));
    chat.save_entries();
    chat.new_conversation();
    assert!(chat.entries.is_empty(), "the new chat starts empty");
    chat.entries.push(Entry::User("second request".into()));
    chat.save_entries();
    chat.queue.push("typed while it worked".into());
    chat.list_conversations();
    let titles: Vec<&str> = chat.past.iter().map(|p| p.title.as_str()).collect();
    assert!(titles.contains(&"first request") && titles.contains(&"second request"), "{titles:?}");
    let first = chat.past.iter().find(|p| p.title == "first request").map(|p| p.key.clone()).expect("the first chat is listed");
    let second = chat.past.iter().find(|p| p.title == "second request").map(|p| p.key.clone()).expect("the second chat is listed");
    chat.switch_conversation(first);
    assert!(matches!(chat.entries.first(), Some(Entry::User(t)) if t == "first request"), "the old chat comes back");
    assert!(chat.queue.is_empty(), "the queued request waits for its own chat");
    chat.switch_conversation(second);
    assert_eq!(chat.queue, ["typed while it worked"], "and is there again when that chat opens");
    let _ = std::fs::remove_dir_all(&dir);
}

fn node(s: &mut figcraft_engine::Session, params: serde_json::Value) -> Option<u64> {
    s.execute("node.create", &params).ok()?["id"].as_u64()
}

#[test]
fn a_new_layer_counts_once_and_an_edited_child_counts_without_its_frame() {
    let mut s = figcraft_engine::Session::new();
    let frame = node(&mut s, json!({"type": "frame", "x": 0, "y": 0, "width": 200, "height": 200})).expect("created");
    let child = node(&mut s, json!({"type": "rectangle", "parent": frame, "x": 10, "y": 10, "width": 20, "height": 20})).expect("created");
    let before = s.ds().expect("a document").doc.clone();

    let card = node(&mut s, json!({"type": "frame", "x": 300, "y": 0, "width": 120, "height": 80})).expect("created");
    node(&mut s, json!({"type": "rectangle", "parent": card, "x": 0, "y": 0, "width": 10, "height": 10})).expect("created");
    s.execute("node.set", &json!({"ids": [child], "width": 40})).expect("resized");
    let after = s.ds().expect("a document").doc.clone();

    let changed = crate::chat::changed_layers(&before, &after);
    assert!(changed.contains(&card), "the new card");
    assert!(changed.contains(&child), "the edited child");
    assert!(!changed.contains(&frame), "not the frame that only holds the edit");
    assert_eq!(changed.len(), 2, "not each child of the new card: {changed:?}");
    assert!(crate::chat::changed_layers(&after, &after).is_empty());
}

/// One of the agent's calls, counted as the control handler counts it.
fn agent_node(chat: &mut Chat, s: &mut figcraft_engine::Session, params: serde_json::Value) -> Option<u64> {
    let before = chat.before_agent_call(s)?;
    let id = node(s, params);
    chat.after_agent_call(s, before);
    id
}

#[test]
fn an_answer_can_be_undone_only_while_nothing_else_changed_after_it() {
    let mut s = figcraft_engine::Session::new();
    let mut chat = Chat::default();
    chat.begin_turn(&s);
    agent_node(&mut chat, &mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20})).expect("created");
    agent_node(&mut chat, &mut s, json!({"type": "ellipse", "x": 40, "y": 0, "width": 20, "height": 20})).expect("created");
    chat.apply(ChatEvent::Done { stopped: false });
    chat.finish_turn(&s);
    let at = chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("a changes line after the answer");
    let Entry::Changes { layers, steps, .. } = &chat.entries[at] else { panic!("a changes line") };
    assert_eq!(layers.len(), 2);
    assert_eq!(*steps, 2, "both edits are undone together");
    assert!(chat.can_undo(at));

    // The person edits after the answer: undoing the answer now would undo their edit first.
    node(&mut s, json!({"type": "rectangle", "x": 80, "y": 0, "width": 20, "height": 20})).expect("created");
    chat.finish_turn(&s);
    assert!(!chat.can_undo(at));

    // They undo their edit and the answer's last step, then make an edit of their own: the undo
    // depth is back where the answer left it, but the last step there is theirs.
    s.execute("edit.undo", &json!({})).expect("undone");
    s.execute("edit.undo", &json!({})).expect("undone");
    node(&mut s, json!({"type": "rectangle", "x": 120, "y": 0, "width": 20, "height": 20})).expect("created");
    chat.finish_turn(&s);
    assert!(!chat.can_undo(at), "Undo answer would undo the person's edit");
}

#[test]
fn an_answer_mixed_with_the_persons_edits_is_not_offered_for_undo() {
    let mut s = figcraft_engine::Session::new();
    let mut chat = Chat::default();
    chat.begin_turn(&s);
    agent_node(&mut chat, &mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20})).expect("created");
    // The person adds a layer while it works.
    node(&mut s, json!({"type": "ellipse", "x": 40, "y": 0, "width": 20, "height": 20})).expect("created");
    chat.apply(ChatEvent::Done { stopped: false });
    chat.finish_turn(&s);
    let at = chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("the changes are still listed");
    assert!(!chat.can_undo(at), "undoing the answer would take the person's edit too");
}

#[test]
fn an_agent_step_the_person_undid_and_replaced_is_not_offered_for_undo() {
    let mut s = figcraft_engine::Session::new();
    let mut chat = Chat::default();
    chat.begin_turn(&s);
    agent_node(&mut chat, &mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20})).expect("created");
    // The person undoes it and makes an edit of their own: the undo depth is back where the
    // agent left it, but the step there is theirs.
    s.execute("edit.undo", &json!({})).expect("undone");
    node(&mut s, json!({"type": "ellipse", "x": 40, "y": 0, "width": 20, "height": 20})).expect("created");
    chat.apply(ChatEvent::Done { stopped: false });
    chat.finish_turn(&s);
    let offered = chat.entries.iter().enumerate().any(|(i, e)| matches!(e, Entry::Changes { .. }) && chat.can_undo(i));
    assert!(!offered, "Undo answer would undo the person's edit");
}

#[test]
fn an_at_sign_starts_a_mention_only_at_a_word_start_and_before_the_cursor() {
    use crate::chat::token_query;
    assert_eq!(token_query("fix @But", 8, '@'), Some((4, "But".to_string())));
    assert_eq!(token_query("@", 1, '@'), Some((0, String::new())));
    assert_eq!(token_query("mail me@home", 12, '@'), None, "inside a word it is text");
    assert_eq!(token_query("fix @Button now", 15, '@'), None, "the cursor moved past it");
    assert_eq!(token_query("/land", 5, '/'), Some((0, "land".to_string())), "a skill");
    assert_eq!(token_query("and/or", 6, '/'), None, "a slash inside a word is text");
}

#[test]
fn a_mention_offers_components_before_other_layers_of_the_same_name() {
    let mut s = figcraft_engine::Session::new();
    let frame = node(&mut s, json!({"type": "frame", "name": "Button row", "x": 0, "y": 0, "width": 200, "height": 60})).expect("created");
    let component = node(&mut s, json!({"type": "component", "name": "Button", "x": 300, "y": 0, "width": 80, "height": 32})).expect("created");
    node(&mut s, json!({"type": "rectangle", "name": "Card", "x": 0, "y": 100, "width": 20, "height": 20})).expect("created");
    let doc = s.ds().expect("a document").doc.clone();

    let hits = crate::chat::mention_candidates(&doc, "butt");
    let ids: Vec<u64> = hits.iter().map(|h| h.layer.id).collect();
    assert_eq!(ids.first(), Some(&component), "the component first: {ids:?}");
    assert!(ids.contains(&frame));
    assert!(!hits.iter().any(|h| h.layer.name == "Card"), "only names that match");
}

#[test]
fn the_design_system_goes_once_per_conversation_until_it_changes() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_none(), "an empty file has none to tell");
    node(&mut app.session, json!({"type": "component", "name": "Button", "x": 0, "y": 0, "width": 80, "height": 32})).expect("created");
    let first = crate::chat::design_system(&mut app, usize::MAX).expect("the components are told");
    assert!(first.contains("Button"));
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_none(), "not again while it is the same");
    node(&mut app.session, json!({"type": "component", "name": "Badge", "x": 0, "y": 60, "width": 40, "height": 20})).expect("created");
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_some_and(|t| t.contains("Badge")), "again once it changed");
}

#[test]
fn a_request_carries_the_design_language_documents_and_again_once_one_changed() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let d = node(&mut app.session, json!({"type": "document", "markdown": "# Voice\n\nShort sentences. No exclamation marks."})).expect("created");
    let first = crate::chat::design_system(&mut app, usize::MAX).expect("a file with only a document still tells it");
    assert!(first.contains("Short sentences. No exclamation marks."), "{first}");
    assert!(!first.contains("Build with it"), "no design system to build with is claimed");
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_none(), "not again while it is the same");
    app.session.execute("node.set", &json!({"id": d, "props": {"markdown": "# Voice\n\nWarm and plain."}})).expect("edited");
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_some_and(|t| t.contains("Warm and plain.")), "again once it changed");

    // An edit of the same length in the middle a long document is shortened by is a change too.
    let long = |word: &str| format!("# Rules\n\n{0}{word}{0}", "Keep it plain. ".repeat(2_000));
    app.session.execute("node.set", &json!({"id": d, "props": {"markdown": long("alpha")}})).expect("edited");
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_some_and(|t| !t.contains("alpha")), "the middle is left out of the request");
    app.session.execute("node.set", &json!({"id": d, "props": {"markdown": long("omega")}})).expect("edited");
    assert!(crate::chat::design_system(&mut app, usize::MAX).is_some(), "again after an edit in the part left out");
}

/// A full design system and long documents, in a fresh conversation.
fn populated() -> Option<crate::FigApp> {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.session.execute("variable.createCollection", &json!({"name": "Theme"})).ok()?;
    for i in 0..300 {
        app.session.execute("style.create", &json!({"type": "paint", "name": format!("Brand colour {i:03}"), "value": "#3366ff"})).ok()?;
        let v = json!({"collection": "Theme", "name": format!("colour/brand/{i:03}"), "type": "color", "value": "#3366ff"});
        app.session.execute("variable.create", &v).ok()?;
    }
    for _ in 0..4 {
        node(&mut app.session, json!({"type": "document", "markdown": "Use the Button component for every action. ".repeat(1_000)}))?;
    }
    Some(app)
}

#[test]
fn the_documents_take_only_the_room_the_rest_of_a_request_leaves() {
    let alone = crate::chat::request_context(&mut populated().expect("file"), &[], "Go", &[]).expect("told");
    assert!(alone.contains("Use the Button component"), "documents go when there is room");
    // A long request leaves the documents less room: the whole request still fits the smallest budget.
    let words = "x".repeat(15_000);
    let crowded = crate::chat::request_context(&mut populated().expect("file"), &[], &words, &[]).expect("told");
    assert!(crowded.len() + 2 + words.len() <= figcraft_agent::session::MIN_REQUEST, "{} bytes", crowded.len() + 2 + words.len());
    assert!(crowded.contains("Use the Button component") && crowded.len() < alone.len(), "the documents gave way, shortened");
}

#[test]
fn a_request_with_an_image_still_fits_when_the_file_has_long_documents() {
    let mut app = populated().expect("file");
    // A small window, reported by the model's endpoint.
    let (base, received) = stand_in(json!({"data": [{"id": "m", "context_window": 64_000, "max_output_tokens": 4_096}]})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    p.vision = true;
    app.chat.agents.providers.push(p.clone());
    let image = figcraft_agent::neutral::Image { mime: "image/png".into(), data: "A".repeat(15_000) };
    let words = "Rebuild this as editable layers";
    let context = crate::chat::request_context(&mut app, &[], words, std::slice::from_ref(&image));
    assert!(context.as_deref().is_some_and(|c| c.contains("Use the Button component")), "the documents still go, shortened");
    let (bridge, remote) = figcraft_agent::bridge::pair("Test", Arc::new(|| {}));
    drop(bridge);
    let mut agent = figcraft_agent::Agent::new(p, remote);
    let r = agent.run_turn_with(words, context, vec![image.clone()], &|_| {}, &Arc::new(std::sync::atomic::AtomicBool::new(false)));
    assert!(r.is_ok(), "{r:?}");
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    assert!(body.contains("Use the Button component") && body.contains(&image.data) && body.contains(words), "documents, image and words sent");
}

/// One HTTP request read from `stream`, for a stand-in model endpoint: its request line and its body
/// (as long as its content-length says).
pub(crate) fn read_request(stream: &std::net::TcpStream) -> (String, Vec<u8>) {
    use std::io::{BufRead, BufReader, Read};
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    let _ = reader.read_line(&mut request);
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
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    (request, body)
}

/// A stand-in OpenAI-compatible endpoint: `GET /models` gets `models`, and every chat request
/// is handed over and answered "Done.".
fn stand_in(models: serde_json::Value) -> Option<(String, std::sync::mpsc::Receiver<String>)> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (bodies, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (request, body) = read_request(&stream);
            let (kind, reply) = if request.starts_with("GET") {
                ("application/json", models.to_string())
            } else {
                let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
                let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                ("text/event-stream", format!("data: {done}\n\ndata: [DONE]\n\n"))
            };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            let _ = stream.flush();
        }
    });
    Some((format!("http://{addr}/v1"), received))
}

#[test]
fn an_agent_tab_request_carries_the_documents_in_its_provider_payload() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    node(&mut app.session, json!({"type": "document", "markdown": "# Voice\n\nNo exclamation marks, ever."})).expect("created");
    let context = crate::chat::request_context(&mut app, &[], "Make a sign-up screen", &[]);

    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    let (bridge, remote) = figcraft_agent::bridge::pair("Test", Arc::new(|| {}));
    drop(bridge);
    let mut agent = figcraft_agent::Agent::new(p, remote);
    let _ = agent.run_turn("Make a sign-up screen", context, &|_| {}, &Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let body = received.recv_timeout(Duration::from_secs(10)).expect("a request reached the endpoint");
    assert!(body.contains("No exclamation marks, ever.") && body.contains("Make a sign-up screen"), "{body}");
}

#[test]
fn the_brief_becomes_variables_and_styles_in_one_undo_step_and_again_without_copies() {
    use figcraft_agent::brief::{Brief, Existing};
    let mut s = figcraft_engine::Session::new();
    let brief = Brief::default();
    let run = |s: &mut figcraft_engine::Session| {
        let existing =
            Existing::from_lists(&s.execute("variable.list", &json!({})).expect("variables"), &s.execute("style.list", &json!({})).expect("styles"));
        s.execute("command.batch", &json!({"label": "Design system", "commands": brief.steps(&existing)}))
    };
    let depth = s.undo_depth().0;
    run(&mut s).expect("the steps run");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    let vars = s.execute("variable.list", &json!({})).expect("variables");
    let theme = vars["collections"].as_array().into_iter().flatten().find(|c| c["name"] == "Theme").expect("a Theme collection");
    assert_eq!(theme["modes"].as_array().map(Vec::len), Some(2), "Light and Dark");
    let count = |s: &mut figcraft_engine::Session| {
        let v = s.execute("variable.list", &json!({})).expect("variables")["variables"].as_array().map_or(0, Vec::len);
        let st = s.execute("style.list", &json!({})).expect("styles").as_array().map_or(0, Vec::len);
        (v, st)
    };
    let made = count(&mut s);
    assert!(made.0 > 40 && made.1 >= 13, "{made:?}");

    run(&mut s).expect("running again works");
    assert_eq!(count(&mut s), made, "no copies");

    s.execute("edit.undo", &json!({})).expect("undo");
    s.execute("edit.undo", &json!({})).expect("undo");
    assert_eq!(count(&mut s), (0, 0), "one undo per run takes it all back");
}

#[test]
fn the_agent_is_told_the_pages_and_a_named_page_means_its_frames() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let home = node(&mut app.session, json!({"type": "frame", "name": "Home", "x": 0, "y": 0, "width": 390, "height": 844})).expect("created");
    app.session.execute("page.add", &json!({"name": "Checkout"})).expect("a page");
    let pages = app.session.execute("page.list", &json!({})).expect("pages");
    let first = pages[0]["id"].as_u64().expect("an id");
    let first_name = pages[0]["name"].as_str().unwrap_or_default().to_string();

    let told = crate::chat::pages_context(&mut app).expect("the pages are told");
    assert!(told.contains("Checkout") && told.contains("\"Home\""), "{told}");
    assert!(crate::chat::pages_context(&mut app).is_none(), "not again while the same");

    let page = crate::chat::LayerRef { id: first, name: first_name };
    let context = crate::chat::selection_context(&mut app, &[page]).expect("context");
    assert!(context.contains("the page"), "{context}");
    assert!(context.contains(&home.to_string()), "the frames on it are what the agent reads");
}

/// Three screens laid out left to right ("Home", "Details", "Cart"), each with a Next button.
fn three_screens(s: &mut figcraft_engine::Session) -> Option<[u64; 3]> {
    let mut ids = [0; 3];
    for (i, name) in ["Home", "Details", "Cart"].into_iter().enumerate() {
        let x = i as f64 * 500.0;
        ids[i] = node(s, json!({"type": "frame", "name": name, "x": x, "y": 0, "width": 390, "height": 844}))?;
        node(s, json!({"type": "rectangle", "name": "Next", "parent": ids[i], "x": 20, "y": 760, "width": 350, "height": 48}))?;
    }
    Some(ids)
}

#[test]
fn add_interactions_takes_the_selected_screens_in_reading_order_and_nothing_else() {
    use figcraft_doc::NodeId;
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let doc = s.doc().expect("a document");
    let screens = crate::chat::selected_screens(doc, &[NodeId(cart), NodeId(home), NodeId(details)]);
    assert_eq!(screens, [NodeId(home), NodeId(details), NodeId(cart)], "left to right, whatever order they were picked in");
    assert!(crate::chat::selected_screens(doc, &[NodeId(home)]).is_empty(), "one frame has nothing to link to");
    let button = doc.node(NodeId(home)).expect("home").children[0];
    assert!(crate::chat::selected_screens(doc, &[NodeId(home), button]).is_empty(), "a layer inside a frame is not a screen");
}

#[test]
fn add_interactions_sends_the_model_the_frames_it_touches_and_the_flow_start() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let [home, details, cart] = three_screens(&mut app.session).expect("screens");
    app.session.execute("select.set", &json!({"ids": [cart, details, home]})).expect("selected");
    app.chat.ensure_loaded(None);
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    app.ui_context = Some(egui::Context::default());
    assert!(crate::chat::interactions_unavailable(&app).is_none());

    crate::chat::add_interactions(&mut app);
    assert_eq!(app.ui.left_tab, crate::LeftTab::Agent, "the answer shows in the Agent tab");
    let shown = app
        .chat
        .entries
        .iter()
        .find_map(|e| if let Entry::User(t) = e { Some(t.clone()) } else { None })
        .expect("the request is in the conversation");
    let at = |text: &str, part: &str| text.find(part).unwrap_or(usize::MAX);
    assert!(at(&shown, "Home") < at(&shown, "Details") && at(&shown, "Details") < at(&shown, "Cart") && at(&shown, "Cart") < shown.len(), "{shown}");
    assert!(crate::chat::interactions_unavailable(&app).is_some(), "not again while it works");

    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    let asked = &body[at(&body, "The frames, in order:").min(body.len())..];
    let order: Vec<usize> = [home, details, cart].iter().map(|id| at(asked, &format!("(id {id})"))).collect();
    assert!(order[0] < order[1] && order[1] < order[2] && order[2] < asked.len(), "every frame by id, in order: {asked}");
    assert!(body.contains("proto.interaction.add") && body.contains("proto.flow.add"), "{body}");
    assert!(body.contains(&format!("\\\"start\\\": {home}}}")), "the flow starts at the first frame: {body}");
}

#[test]
fn add_interactions_without_a_model_says_why_and_sends_nothing() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let ids = three_screens(&mut app.session).expect("screens");
    app.session.execute("select.set", &json!({"ids": ids})).expect("selected");
    app.chat.ensure_loaded(None);
    app.ui_context = Some(egui::Context::default());
    assert!(crate::chat::interactions_unavailable(&app).is_some_and(|why| why.contains("model")));
    crate::chat::add_interactions(&mut app);
    assert!(!app.chat.running && !app.chat.entries.iter().any(|e| matches!(e, Entry::User(_))), "nothing was sent");
}

#[test]
fn the_links_add_interactions_asks_for_play_and_come_back_in_one_answer_undo() {
    use figcraft_doc::{NodeId, NodeKind};
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let next = |s: &figcraft_engine::Session, f: u64| s.doc().ok().and_then(|d| d.node(NodeId(f))).and_then(|n| n.children.first()).map(|c| c.0);
    let (a, b) = (next(&s, home).expect("a button"), next(&s, details).expect("a button"));
    let mut chat = Chat::default();
    chat.begin_turn(&s);
    // The calls the request asks for, with the parameters it names.
    for (command, params) in [
        ("proto.interaction.add", json!({"id": a, "dest": details})),
        ("proto.interaction.add", json!({"id": b, "dest": cart})),
        ("proto.flow.add", json!({"start": home})),
    ] {
        let before = chat.before_agent_call(&s).expect("counted");
        s.execute(command, &params).expect(command);
        chat.after_agent_call(&s, before);
    }
    chat.apply(ChatEvent::Done { stopped: false });
    chat.finish_turn(&s);
    let linked = |s: &figcraft_engine::Session| {
        let Ok(d) = s.doc() else { return (0, 0) };
        let clicks = [a, b].iter().filter(|l| d.node(NodeId(**l)).is_some_and(|n| !n.interactions.is_empty())).count();
        let flows = d.pages.first().and_then(|p| d.node(*p)).map_or(0, |n| match &n.kind {
            NodeKind::Page { flows, .. } => flows.len(),
            _ => 0,
        });
        (clicks, flows)
    };
    assert_eq!(linked(&s), (2, 1));
    let presented = s.execute("proto.present", &json!({"start": home}));
    assert!(presented.is_ok(), "the flow plays: {presented:?}");
    let at = chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("a changes line after the answer");
    assert!(chat.can_undo(at));
    let Entry::Changes { steps, .. } = &chat.entries[at] else { panic!("a changes line") };
    for _ in 0..*steps {
        s.execute("edit.undo", &json!({"scope": "file"})).expect("undone");
    }
    assert_eq!(linked(&s), (0, 0), "the answer's Undo takes every link and the flow back");
}
