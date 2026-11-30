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
        Entry::Tool { title, summary, state } => {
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
    chat.list_conversations();
    let titles: Vec<&str> = chat.past.iter().map(|p| p.title.as_str()).collect();
    assert!(titles.contains(&"first request") && titles.contains(&"second request"), "{titles:?}");
    let first = chat.past.iter().find(|p| p.title == "first request").map(|p| p.key.clone()).expect("the first chat is listed");
    chat.switch_conversation(first);
    assert!(matches!(chat.entries.first(), Some(Entry::User(t)) if t == "first request"), "the old chat comes back");
    let _ = std::fs::remove_dir_all(&dir);
}
