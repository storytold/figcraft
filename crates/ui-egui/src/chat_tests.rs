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

/// One answer whose agent adds `n` layers, one undo step each: the layers, and its changes line.
fn answer(chat: &mut Chat, s: &mut figcraft_engine::Session, n: usize) -> Option<(Vec<u64>, usize)> {
    chat.begin_turn(s);
    let made = (0..n).filter_map(|i| agent_node(chat, s, json!({"type": "rectangle", "x": i * 30, "y": 100, "width": 20, "height": 20}))).collect();
    chat.apply(ChatEvent::Done { stopped: false });
    chat.finish_turn(s);
    Some((made, chat.entries.iter().rposition(|e| matches!(e, Entry::Changes { .. }))?))
}

#[test]
fn an_answer_on_a_full_undo_history_is_still_undone_as_a_whole() {
    use figcraft_doc::NodeId;
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.session.ds_mut().expect("a document").history.limit = 3;
    let mut earlier = Vec::new();
    for i in 0..4 {
        earlier.push(node(&mut app.session, json!({"type": "rectangle", "x": i * 30, "y": 0, "width": 20, "height": 20})).expect("created"));
    }
    let full = app.session.undo_depth().0;
    // As many steps as the history keeps: every step from before the answer is dropped.
    let (ours, at) = answer(&mut app.chat, &mut app.session, full).expect("a changes line after the answer");
    assert_eq!(app.session.undo_depth().0, full, "a full history drops its oldest step for each new one");
    assert!(app.chat.can_undo(at), "Undo answer is offered");
    crate::chat::undo_changes(&mut app, at, true);
    let doc = app.session.doc().expect("a document");
    assert!(ours.iter().all(|id| !doc.contains(NodeId(*id))), "the answer's layers are gone");
    assert!(earlier.iter().all(|id| doc.contains(NodeId(*id))), "and nothing from before it");

    // More steps than the history keeps: the first ones can no longer be undone, so neither can
    // the answer as a whole.
    let (_, at) = answer(&mut app.chat, &mut app.session, full + 1).expect("a changes line after the answer");
    assert!(!app.chat.can_undo(at), "Undo answer would take back only part of it");
    assert!(app.chat.entries.iter().any(|e| matches!(e, Entry::Note(n) if n.contains("undo history keeps"))), "and the conversation says why");
}

#[test]
fn an_answer_made_while_its_file_was_in_the_back_is_undone_as_a_whole_back_in_front() {
    use figcraft_doc::{NodeId, NodeKind};
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let next = s.doc().ok().and_then(|d| d.node(NodeId(home))).and_then(|n| n.children.first()).map(|c| c.0).expect("a button");
    s.execute("select.set", &json!({"ids": [home, details, cart]})).expect("selected");
    let calls = tool_calls(&[("proto.interaction.add", json!({"id": next, "dest": details})), ("proto.flow.add", json!({"start": home}))]);
    let (mut u, _received) = agent_tab(s, vec![calls]).expect("stand-in");
    // Conversations are kept in files, and read back when they are on screen again.
    let dir = std::env::temp_dir().join(format!("figcraft-chat-back-{}", std::process::id()));
    u.app.chat.chats_dir = Some(dir.clone());
    let file = u.app.session.ds().expect("a document").uid;
    crate::chat::add_interactions(&mut u.app);
    assert!(u.app.chat.running, "sent");
    // The person opens another file while the agent works: the answer goes on in the turn's
    // file and ends there, while the Agent tab shows the other file's conversation.
    u.app.run("file.new", json!({"name": "Other"}));
    settle(&mut u);
    u.frames(3, Vec::new);
    let linked = |u: &crate::present_tests::Ui| {
        let Some(d) = u.app.session.docs.iter().find(|d| d.uid == file).map(|d| d.doc.clone()) else { return (false, false) };
        let flows = d.pages.first().and_then(|p| d.node(*p)).is_some_and(|n| matches!(&n.kind, NodeKind::Page { flows, .. } if !flows.is_empty()));
        (d.node(NodeId(next)).is_some_and(|n| !n.interactions.is_empty()), flows)
    };
    assert_eq!(linked(&u), (true, true), "the link and the flow are in the turn's file");
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::Changes { .. })), "the Agent tab shows the other file's conversation");

    // Back in the turn's file, its conversation is on screen again, from its file.
    let back = u.app.session.docs.iter().position(|d| d.uid == file).expect("still open");
    u.app.run("doc.switch", json!({"index": back}));
    u.frames(3, Vec::new);
    let at = u.app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("a changes line after the answer");
    assert!(u.app.chat.can_undo(at), "Undo answer is offered");
    crate::chat::undo_changes(&mut u.app, at, true);
    assert_eq!(linked(&u), (false, false), "one Undo takes the link and the flow back");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn undo_answer_takes_back_the_agents_steps_and_not_an_earlier_edit_on_another_page() {
    use figcraft_doc::NodeId;
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let s = &mut app.session;
    let first = node(s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20})).expect("created");
    s.execute("page.add", &json!({"name": "Second"})).expect("a page");
    s.execute("page.select", &json!({"index": 1})).expect("on it");
    let second = node(s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20})).expect("created");
    s.execute("page.select", &json!({"index": 0})).expect("back");
    // The person's edits: one on each page, the second page's last.
    s.execute("node.set", &json!({"ids": [first], "width": 40})).expect("resized");
    s.execute("page.select", &json!({"index": 1})).expect("on it");
    s.execute("node.set", &json!({"ids": [second], "width": 40})).expect("resized");
    s.execute("page.select", &json!({"index": 0})).expect("back");
    let width = |app: &crate::FigApp, id: u64| app.session.doc().ok().and_then(|d| d.node(NodeId(id))).map(|n| n.local_rect().width());

    // An answer that only adds a layer on the first page: its Undo takes back that layer alone.
    let (ours, at) = answer(&mut app.chat, &mut app.session, 1).expect("a changes line after the answer");
    assert!(app.chat.can_undo(at), "Undo answer is offered");
    crate::chat::undo_changes(&mut app, at, true);
    let doc = app.session.doc().expect("a document");
    assert!(ours.iter().all(|id| !doc.contains(NodeId(*id))), "the answer's layer is gone");
    assert_eq!((width(&app, first), width(&app, second)), (Some(40.0), Some(40.0)), "both of the person's edits stay");

    // An answer whose agent undoes the first page's edit (below the second page's) and then adds
    // a layer: undoing that layer alone would not take the answer back, and its Undo must never
    // reach the second page's edit.
    app.chat.begin_turn(&app.session);
    let before = app.chat.before_agent_call(&app.session).expect("a history");
    app.session.execute("edit.undo", &json!({"scope": "page"})).expect("undone");
    app.chat.after_agent_call(&app.session, before);
    assert_eq!(width(&app, first), Some(20.0), "the first page's edit was undone");
    agent_node(&mut app.chat, &mut app.session, json!({"type": "ellipse", "x": 60, "y": 0, "width": 20, "height": 20})).expect("created");
    app.chat.apply(ChatEvent::Done { stopped: false });
    app.chat.finish_turn(&app.session);
    let at = app.chat.entries.iter().rposition(|e| matches!(e, Entry::Changes { .. })).expect("a changes line after the answer");
    crate::chat::undo_changes(&mut app, at, true);
    assert_eq!(width(&app, second), Some(40.0), "the second page's edit stays");
    assert!(!app.chat.can_undo(at), "Undo answer is not offered for part of an answer");
}

#[test]
fn an_answer_in_a_shared_file_with_a_full_history_can_be_undone() {
    let (mut h, rect) = crate::live_tests::Harness::new();
    h.frames(3);
    h.joined();
    h.sync();
    let uid = h.app.session.ds().expect("the shared file").uid;
    assert!(h.app.session.live_doc(uid), "the shared file is in front");
    for i in 0..figcraft_engine::figcraft_collab::HISTORY_LIMIT {
        h.app.session.execute("node.set", &json!({"ids": [rect.0], "x": i})).expect("moved");
    }
    let full = h.app.session.undo_depth().0;
    let (_, at) = answer(&mut h.app.chat, &mut h.app.session, 2).expect("a changes line after the answer");
    assert_eq!(h.app.session.undo_depth().0, full, "a full shared history drops its oldest step for each new one");
    let Entry::Changes { steps, .. } = &h.app.chat.entries[at] else { panic!("a changes line") };
    assert_eq!(*steps, 2, "both of the answer's steps count");
    assert!(h.app.chat.can_undo(at), "Undo answer is offered");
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
    scripted(models, Vec::new())
}

/// [`stand_in`] whose first chat requests get `replies` (one streamed chunk each), in order; a
/// `null` reply refuses its request.
fn scripted(models: serde_json::Value, replies: Vec<serde_json::Value>) -> Option<(String, std::sync::mpsc::Receiver<String>)> {
    use std::io::Write;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let addr = listener.local_addr().ok()?;
    let (bodies, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let (request, body) = read_request(&stream);
            let (status, kind, reply) = if request.starts_with("GET") {
                ("200 OK", "application/json", models.to_string())
            } else {
                let _ = bodies.send(String::from_utf8_lossy(&body).into_owned());
                let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
                match replies.next().unwrap_or(done) {
                    serde_json::Value::Null => ("400 Bad Request", "application/json", json!({"error": {"message": "refused"}}).to_string()),
                    chunk => ("200 OK", "text/event-stream", format!("data: {chunk}\n\ndata: [DONE]\n\n")),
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

/// A stand-in model connected to `app`, with the given replies.
fn connect(app: &mut crate::FigApp, replies: Vec<serde_json::Value>) -> Option<std::sync::mpsc::Receiver<String>> {
    app.chat.ensure_loaded(None);
    let (base, received) = scripted(json!({"data": []}), replies)?;
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    app.chat.agents.review = false;
    app.chat.auto = true;
    Some(received)
}

#[test]
fn add_interactions_sends_the_frames_as_laid_out_now_and_leaves_the_composer_alone() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let [home, details, cart] = three_screens(&mut app.session).expect("screens");
    app.session.execute("select.set", &json!({"ids": [cart, details, home]})).expect("selected");
    let received = connect(&mut app, Vec::new()).expect("stand-in");
    app.ui_context = Some(egui::Context::default());
    // The conversation is this file's already (as once the Agent tab has drawn), with three design
    // variants and a half-written request with a layer named in it.
    let (name, uid) = app.session.ds().map(|d| (d.doc.name.clone(), d.uid)).unwrap_or_default();
    app.chat.doc_key = Some(crate::chat::slug(&crate::chat::untitled_key(&name, crate::chat::launch_id(), uid)));
    app.chat.agents.variants = 3;
    app.chat.draft = "Make the cart greener".into();
    app.chat.mentioned.push((crate::chat::LayerRef { id: cart, name: "Cart".into() }, crate::icons::Icon::Frame));
    // Home moves to the end of the row after it was selected: the selection itself is the same.
    app.session.execute("node.set", &json!({"ids": [home], "x": 1500})).expect("moved");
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
    assert!(at(&shown, "Details") < at(&shown, "Cart") && at(&shown, "Cart") < at(&shown, "Home") && at(&shown, "Home") < shown.len(), "{shown}");
    assert!(crate::chat::interactions_unavailable(&app).is_some(), "not again while it works");
    assert_eq!(app.chat.draft, "Make the cart greener", "the person's draft is still there");
    assert_eq!(app.chat.mentioned.len(), 1, "and the layer they named");

    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    let asked = &body[at(&body, "The frames, in order:").min(body.len())..];
    let order: Vec<usize> = [details, cart, home].iter().map(|id| at(asked, &format!("(id {id})"))).collect();
    assert!(order[0] < order[1] && order[1] < order[2] && order[2] < asked.len(), "every frame by id, in the order they stand now: {asked}");
    assert!(body.contains(&format!("\\\"start\\\": {details}}}")), "the flow starts at the first frame: {body}");
    assert!(!body.contains("Make the cart greener"), "the draft did not go with it");
    assert!(!body.contains("versions of this design side by side"), "no design variants: {body}");
}

#[test]
fn the_prototype_tab_links_every_listed_frame_and_keeps_the_composers_left_out_layers() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let [home, details, cart] = three_screens(&mut app.session).expect("screens");
    app.session.execute("select.set", &json!({"ids": [home, details, cart]})).expect("selected");
    let received = connect(&mut app, Vec::new()).expect("stand-in");
    app.ui_context = Some(egui::Context::default());
    // The person took Home off the composer's request.
    crate::chat::ask(&mut app, None);
    app.chat.excluded.push(home);

    crate::chat::add_interactions(&mut app);
    assert_eq!(app.chat.excluded, [home], "Home stays off the composer's next request");
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    let asked = &body[body.find("The frames, in order:").unwrap_or(body.len())..];
    assert!([home, details, cart].iter().all(|id| asked.contains(&format!("(id {id})"))), "every frame the panel lists: {asked}");
}

#[test]
fn a_new_unsaved_file_never_opens_an_earlier_runs_conversation() {
    let dir = std::env::temp_dir().join(format!("figcraft-chat-untitled-{}", std::process::id()));
    let mut s = figcraft_engine::Session::new();
    three_screens(&mut s).expect("screens");
    let (name, uid) = s.ds().map(|d| (d.doc.name.clone(), d.uid)).expect("a document");
    // An earlier run's unsaved file of the same name and uid (uids count from 1 in every run), under
    // this key and the ones used before it.
    let earlier = [crate::chat::untitled_key(&name, crate::chat::launch_id() ^ 1, uid), format!("untitled:{name}:{uid}"), format!("untitled:{name}")];
    for raw in &earlier {
        let mut c = Chat::default();
        c.chats_dir = Some(dir.clone());
        c.doc_key = Some(crate::chat::slug(raw));
        c.entries.push(Entry::User("The earlier file's request".into()));
        c.save_entries();
    }
    let mut u = crate::present_tests::Ui::new(s);
    u.app.chat.ensure_loaded(None);
    u.app.chat.chats_dir = Some(dir.clone());
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.app.ui.open_left_panel();
    u.frames(2, Vec::new);
    let key = u.app.chat.doc_key.clone();
    assert!(key.is_some() && earlier.iter().all(|raw| key.as_deref() != Some(crate::chat::slug(raw).as_str())), "a key of its own");
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::User(_))), "not the earlier file's conversation");
    // The earlier conversation is there, under its own key.
    let mut c = Chat::default();
    c.chats_dir = Some(dir.clone());
    c.doc_key = Some(crate::chat::slug(&earlier[0]));
    assert!(!c.load_entries().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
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

/// Frames until the agent's turn is over.
fn settle(u: &mut crate::present_tests::Ui) {
    for _ in 0..1500 {
        if !u.app.chat.running {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
        u.frame(vec![]);
    }
    assert!(!u.app.chat.running, "the turn ended");
}

/// The Agent tab open on `s` with a stand-in model giving `replies`.
fn agent_tab(s: figcraft_engine::Session, replies: Vec<serde_json::Value>) -> Option<(crate::present_tests::Ui, std::sync::mpsc::Receiver<String>)> {
    let mut u = crate::present_tests::Ui::new(s);
    let received = connect(&mut u.app, replies)?;
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.app.ui.open_left_panel();
    u.frame(vec![]);
    Some((u, received))
}

/// The last error card in the conversation.
fn last_error(u: &crate::present_tests::Ui) -> Option<usize> {
    u.app.chat.entries.iter().rposition(|e| matches!(e, Entry::Error(_)))
}

#[test]
fn try_again_resends_add_interactions_with_its_frames_and_leaves_the_composer_alone() {
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let banner =
        node(&mut s, json!({"type": "rectangle", "name": "Unrelated banner", "x": 0, "y": 1200, "width": 300, "height": 60})).expect("created");
    s.execute("select.set", &json!({"ids": [home, details, cart]})).expect("selected");
    // The model refuses the first request.
    let (mut u, received) = agent_tab(s, vec![serde_json::Value::Null]).expect("stand-in");
    crate::chat::add_interactions(&mut u.app);
    settle(&mut u);
    assert!(received.recv_timeout(Duration::from_secs(10)).is_ok(), "the first request went");
    while received.try_recv().is_ok() {}

    // Meanwhile the person selected something else and started another request.
    u.app.session.execute("select.set", &json!({"ids": [banner]})).expect("selected");
    u.frame(vec![]);
    u.app.chat.draft = "Make the banner taller".into();
    u.app.chat.mentioned.push((crate::chat::LayerRef { id: banner, name: "Unrelated banner".into() }, crate::icons::Icon::Rectangle));
    let card = last_error(&u).expect("an error card");
    let ctx = u.ctx.clone();
    crate::chat::retry_last(&mut u.app, &ctx, card);
    let body = received.recv_timeout(Duration::from_secs(10)).expect("Try again reached the model");
    settle(&mut u);

    let at = |text: &str, part: &str| text.find(part).unwrap_or(usize::MAX);
    let asked = &body[at(&body, "The frames, in order:").min(body.len())..];
    assert!([home, details, cart].iter().all(|id| asked.contains(&format!("(id {id})"))), "the same frames: {asked}");
    // The layers it carries are the frames (the banner shows only in the file's page list).
    let attached = &body[at(&body, "attached these layers to the request:").min(body.len())..];
    let attached = attached.split("Work on them").next().unwrap_or_default();
    assert!(["Home", "Details", "Cart"].iter().all(|n| attached.contains(n)), "the frames are attached: {attached}");
    assert!(!attached.contains("Unrelated banner"), "not the new selection or the layer named in the draft: {attached}");
    assert!(!body.contains("Make the banner taller"), "nor the draft: {body}");
    assert_eq!(u.app.chat.draft, "Make the banner taller", "the draft is still there");
    assert_eq!(u.app.chat.mentioned.len(), 1, "and the layer named in it");
}

#[test]
fn another_unsaved_file_of_the_same_name_has_its_own_conversation_and_no_try_again() {
    let mut s = figcraft_engine::Session::new();
    let screens = three_screens(&mut s).expect("screens");
    s.execute("select.set", &json!({"ids": screens})).expect("selected");
    // The model refuses Add interactions.
    let (mut u, received) = agent_tab(s, vec![serde_json::Value::Null]).expect("stand-in");
    crate::chat::add_interactions(&mut u.app);
    settle(&mut u);
    assert!(received.recv_timeout(Duration::from_secs(10)).is_ok(), "the first request went");
    while received.try_recv().is_ok() {}
    let card = last_error(&u).expect("an error card");
    let first = u.app.session.ds().map(|d| d.uid).ok();
    assert!(u.app.chat.can_retry(card, first), "its own card retries it");

    // A second unsaved file with the same name, whose layers have the same ids.
    let name = u.app.session.doc().map(|d| d.name.clone()).unwrap_or_default();
    u.app.session.execute("file.new", &json!({"name": name})).expect("a new file");
    assert_eq!(u.app.session.doc().map(|d| d.name.clone()).ok(), Some(name), "the same name");
    let others = three_screens(&mut u.app.session).expect("screens");
    assert_eq!(others, screens, "the same layer ids");
    u.frame(vec![]);
    assert!(!u.app.chat.entries.iter().any(|e| matches!(e, Entry::Error(_) | Entry::User(_))), "its own, empty conversation");
    let second = u.app.session.ds().map(|d| d.uid).ok();
    assert!((0..=card).all(|i| !u.app.chat.can_retry(i, second)), "nothing to try again here");
    let ctx = u.ctx.clone();
    crate::chat::retry_last(&mut u.app, &ctx, card);
    assert!(!u.app.chat.running && received.recv_timeout(Duration::from_millis(300)).is_err(), "nothing was sent");

    // A request of its own goes without the other file's Add interactions.
    crate::chat::ask(&mut u.app, Some("Make the header blue"));
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    settle(&mut u);
    assert!(body.contains("Make the header blue") && !body.contains("The frames, in order:"), "{body}");
}

#[test]
fn try_again_on_an_older_error_card_does_not_send_the_newer_request() {
    let mut s = figcraft_engine::Session::new();
    let screens = three_screens(&mut s).expect("screens");
    s.execute("select.set", &json!({"ids": screens})).expect("selected");
    // The model refuses both requests.
    let (mut u, received) = agent_tab(s, vec![serde_json::Value::Null, serde_json::Value::Null]).expect("stand-in");
    crate::chat::add_interactions(&mut u.app);
    settle(&mut u);
    let older = last_error(&u).expect("Add interactions failed");
    crate::chat::ask(&mut u.app, Some("Make the header blue"));
    settle(&mut u);
    let newer = last_error(&u).expect("the second request failed");
    assert!(newer > older);
    while received.recv_timeout(Duration::from_millis(300)).is_ok() {}
    let doc = u.app.session.ds().map(|d| d.uid).ok();
    assert!(!u.app.chat.can_retry(older, doc), "the older card offers no Try again");
    assert!(u.app.chat.can_retry(newer, doc), "the newer one does");

    let requests = |u: &crate::present_tests::Ui| u.app.chat.entries.iter().filter(|e| matches!(e, Entry::User(_))).count();
    let before = requests(&u);
    let ctx = u.ctx.clone();
    crate::chat::retry_last(&mut u.app, &ctx, older);
    assert_eq!(requests(&u), before, "the older card sent nothing");
    assert!(!u.app.chat.running && received.recv_timeout(Duration::from_millis(300)).is_err());
    crate::chat::retry_last(&mut u.app, &ctx, newer);
    let again = u.app.chat.entries.iter().rev().find_map(|e| if let Entry::User(t) = e { Some(t.clone()) } else { None });
    assert_eq!(again.as_deref(), Some("Make the header blue"), "the newer card sends its own request");
    assert!(received.recv_timeout(Duration::from_secs(10)).is_ok());
    settle(&mut u);
}

#[test]
fn the_agent_tab_offers_add_interactions_without_a_model_and_says_why_it_is_unavailable() {
    let mut s = figcraft_engine::Session::new();
    let ids = three_screens(&mut s).expect("screens");
    let mut u = crate::present_tests::Ui::new(s);
    u.app.chat.ensure_loaded(None);
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.app.ui.open_left_panel();
    let why = "Connect a model in the Agent tab to add interactions with the agent.";
    let shown = |u: &mut crate::present_tests::Ui| {
        let out = u.frame_output(vec![]);
        let shapes = crate::live_tests::flat(&out.shapes);
        crate::live_tests::has_text(&shapes, why)
    };
    assert!(!shown(&mut u), "nothing to link with nothing selected");
    u.app.session.execute("select.set", &json!({"ids": ids})).expect("selected");
    u.frame(vec![]);
    assert!(shown(&mut u), "three screens selected: the ask shows, with why it can't run");

    // An image attached to the next request changes nothing about it.
    let png = u.app.session.execute("file.export", &json!({"format": "png", "scale": 0.1, "ids": [ids[0]]})).expect("exported");
    let data = png["data"].as_str().unwrap_or_default();
    let data = data.split_once(',').map_or(data, |(_, b)| b);
    let bytes = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.decode(data.trim()).expect("a PNG")
    };
    let ctx = u.ctx.clone();
    u.app.chat.attach_png(&ctx, "Screen".into(), &bytes);
    assert_eq!(u.app.chat.images.len(), 1, "attached");
    assert!(shown(&mut u), "still offered, and still says why, with an image attached");
}

/// One streamed answer that runs these engine commands, each with `run_command`.
fn tool_calls(calls: &[(&str, serde_json::Value)]) -> serde_json::Value {
    let list: Vec<serde_json::Value> = calls
        .iter()
        .enumerate()
        .map(|(i, (command, params))| {
            let args = json!({"command": command, "params": params}).to_string();
            json!({"index": i, "id": format!("call{i}"), "type": "function", "function": {"name": "run_command", "arguments": args}})
        })
        .collect();
    json!({"choices": [{"delta": {"tool_calls": list}, "finish_reason": "tool_calls"}]})
}

/// The centre of the presenter's hotspot on `layer`.
fn hotspot(u: &crate::present_tests::Ui, layer: u64) -> Option<egui::Pos2> {
    let hot = u.app.inspect()["presenter"]["hotspots"].as_array().cloned().unwrap_or_default();
    let rect = hot.iter().find(|h| h["id"] == json!(layer))?["rect"].as_array()?.clone();
    let r: Vec<f32> = rect.iter().filter_map(serde_json::Value::as_f64).map(|v| v as f32).collect();
    (r.len() == 4).then(|| egui::pos2((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0))
}

#[test]
fn an_add_interactions_answer_plays_in_the_presenter_and_its_undo_takes_it_all_back() {
    use figcraft_doc::{NodeId, NodeKind};
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let button = |s: &mut figcraft_engine::Session, parent: u64, name: &str, x: f64| {
        node(s, json!({"type": "rectangle", "name": name, "parent": parent, "x": x, "y": 20, "width": 80, "height": 40}))
    };
    let next = |s: &figcraft_engine::Session, f: u64| s.doc().ok().and_then(|d| d.node(NodeId(f))).and_then(|n| n.children.first()).map(|c| c.0);
    let (home_next, details_next) = (next(&s, home).expect("a button"), next(&s, details).expect("a button"));
    let details_back = button(&mut s, details, "Back", 20.0).expect("created");
    let cart_back = button(&mut s, cart, "Back", 20.0).expect("created");
    let home_menu_cart = button(&mut s, home, "Menu / Cart", 280.0).expect("created");
    s.execute("select.set", &json!({"ids": [home, details, cart]})).expect("selected");

    // The model answers with the links the request asks for, then says it is done.
    let navigate = |id: u64, dest: u64| json!({"id": id, "dest": dest});
    let calls = tool_calls(&[
        ("proto.interaction.add", navigate(home_next, details)),
        ("proto.interaction.add", navigate(details_next, cart)),
        ("proto.interaction.add", navigate(details_back, home)),
        ("proto.interaction.add", navigate(cart_back, details)),
        ("proto.interaction.add", navigate(home_menu_cart, cart)),
        ("proto.flow.add", json!({"start": home})),
    ]);
    let mut u = crate::present_tests::Ui::new(s);
    let _received = connect(&mut u.app, vec![calls]).expect("stand-in");
    u.frame(vec![]);
    crate::chat::add_interactions(&mut u.app);
    assert!(u.app.chat.running, "sent");
    for _ in 0..1500 {
        if !u.app.chat.running {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
        u.frame(vec![]);
    }
    assert!(!u.app.chat.running, "the turn ended");
    let links = [home_next, details_next, details_back, cart_back, home_menu_cart];
    let linked = |u: &crate::present_tests::Ui| {
        let Ok(d) = u.app.session.doc() else { return (0, 0) };
        let clicks = links.iter().filter(|l| d.node(NodeId(**l)).is_some_and(|n| !n.interactions.is_empty())).count();
        let flows = d.pages.first().and_then(|p| d.node(*p)).map_or(0, |n| match &n.kind {
            NodeKind::Page { flows, .. } => flows.iter().filter(|f| f.start == NodeId(home)).count(),
            _ => 0,
        });
        (clicks, flows)
    };
    assert_eq!(linked(&u), (links.len(), 1), "every link and the flow from Home");

    // The flow plays: Next, Back and the menu item each go where they say.
    let current = |u: &crate::present_tests::Ui| u.app.inspect()["presenter"]["current"].as_u64();
    let click = |u: &mut crate::present_tests::Ui, layer: u64| {
        let at = hotspot(u, layer).unwrap_or_else(|| panic!("a hotspot on {layer}"));
        u.button(at, true);
        u.button(at, false);
        u.frames(60, Vec::new);
    };
    u.run("proto.present", json!({"start": home}));
    assert_eq!(current(&u), Some(home));
    click(&mut u, home_next);
    assert_eq!(current(&u), Some(details), "Next");
    click(&mut u, details_back);
    assert_eq!(current(&u), Some(home), "Back");
    click(&mut u, home_menu_cart);
    assert_eq!(current(&u), Some(cart), "the menu item");
    u.app.ui.present = None;
    u.frame(vec![]);

    // One Undo on the answer takes all of it back.
    let at = u.app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("a changes line after the answer");
    crate::chat::undo_changes(&mut u.app, at, true);
    assert_eq!(linked(&u), (0, 0), "the answer's Undo takes every link and the flow back");
}

#[test]
fn add_interactions_is_not_self_reviewed_where_other_requests_are() {
    let mut s = figcraft_engine::Session::new();
    let [home, details, cart] = three_screens(&mut s).expect("screens");
    let next = |s: &figcraft_engine::Session, f: u64| {
        s.doc().ok().and_then(|d| d.node(figcraft_doc::NodeId(f))).and_then(|n| n.children.first()).map(|c| c.0)
    };
    let (home_next, details_next) = (next(&s, home).expect("a button"), next(&s, details).expect("a button"));
    s.execute("select.set", &json!({"ids": [home, details, cart]})).expect("selected");
    let link = |id: u64, dest: u64| tool_calls(&[("proto.interaction.add", json!({"id": id, "dest": dest}))]);
    let done = json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]});
    // Add interactions links a layer and is done; the ordinary request after it links another.
    let (mut u, received) = agent_tab(s, vec![link(home_next, details), done, link(details_next, cart)]).expect("stand-in");
    // Self-review on, with a model that reads images.
    u.app.chat.agents.review = true;
    if let Some(p) = u.app.chat.agents.providers.last_mut() {
        p.vision = true;
    }
    let reviewed = |received: &std::sync::mpsc::Receiver<String>| received.try_iter().any(|body| body.contains("Automatic self-review"));

    crate::chat::add_interactions(&mut u.app);
    assert!(u.app.chat.running, "sent");
    settle(&mut u);
    assert!(!reviewed(&received), "Add interactions changes only its links: no review that would restyle the canvas");

    u.app.chat.draft = "Link Details to Cart".into();
    let ctx = u.ctx.clone();
    crate::chat::send(&mut u.app, &ctx);
    assert!(u.app.chat.running, "sent");
    settle(&mut u);
    assert!(reviewed(&received), "an ordinary request that edits is still reviewed");
}
