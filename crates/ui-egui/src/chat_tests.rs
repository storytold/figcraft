//! The chat panel's own behaviour: how worker events become the conversation, and that a tool
//! call really becomes a control request whose answer reaches the agent thread.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::chat::{Chat, Entry, ToolState};
use crate::control::ControlReply;
use figcraft_agent::ChatEvent;

#[test]
fn the_attachment_shows_the_source_size_and_can_be_removed_by_keyboard() {
    use crate::home_recents_tests::press;
    use crate::live_tests::{flat, texts};
    use egui::{Key, accesskit::Role};

    let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    // The tiny GIF we generate here has a different byte count from the PNG sent to a model.
    let mut gif = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(1, 1).write_to(&mut gif, image::ImageFormat::Gif).unwrap();
    let name = "A long reference image name that cannot fit in a single attachment.gif";
    let size = format!("{} B", gif.get_ref().len());
    u.app.chat.attach_png(&u.ctx, name.into(), gif.get_ref());
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    assert!(texts(&flat(&out.shapes)).iter().any(|(s, _, _)| s.contains('…') && s.contains(&size)));
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    for role in [Role::Image, Role::Button] {
        assert!(nodes.iter().any(|(_, n)| n.role() == role && n.label().is_some_and(|s| s.contains(name) && s.contains(&size))));
    }
    // Shift+F6 moves from the canvas to the sidebar. Tab then walks the panel controls.
    crate::shortcuts_tests::press(&mut u, Key::F6, egui::Modifiers::SHIFT);
    let mut seen = Vec::new();
    for _ in 0..100 {
        let focused = crate::a11y::focused_name(&u.ctx);
        if focused.contains(name) {
            break;
        }
        seen.push(focused);
        press(&mut u, Key::Tab);
    }
    assert!(crate::a11y::focused_name(&u.ctx).contains(name), "{seen:?}");
    press(&mut u, Key::Enter);
    assert!(u.app.chat.images.is_empty());
}

#[test]
fn attachment_limits_apply_before_decoding() {
    let ctx = egui::Context::default();
    let mut chat = Chat::default();
    let mut gif = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(1, 1).write_to(&mut gif, image::ImageFormat::Gif).unwrap();
    let mut bytes = gif.into_inner();
    chat.attach_png(&ctx, "small.gif".into(), &bytes);
    assert_eq!(chat.images.len(), 1);
    assert!(chat.error.is_none());

    // Change only the logical screen dimensions of the generated one-pixel GIF.
    let mut oversized = bytes.clone();
    oversized[6..10].fill(0xff);
    chat.attach_png(&ctx, "oversized.gif".into(), &oversized);
    assert_eq!(chat.images.len(), 1);
    let dimension_error = image::ImageError::Limits(image::error::LimitErrorKind::DimensionError.into());
    assert!(chat.error.as_deref().unwrap().contains(&dimension_error.to_string()));

    chat.error = None;
    bytes.resize(crate::MAX_CLIPBOARD_PNG_BYTES + 1, 0);
    chat.attach_png(&ctx, "padded.gif".into(), &bytes);
    assert_eq!(chat.images.len(), 1);
    assert!(chat.error.is_some());
}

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
        summary: None,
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
    chat.apply(ChatEvent::ToolEnd {
        id: "t1".into(),
        name: "save_file".into(),
        ok: false,
        title: "save_file".into(),
        text: "denied".into(),
        summary: None,
    });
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
        requests = chat.take_bridge_calls(|| None, false);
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
fn a_request_of_a_call_that_is_no_longer_wanted_never_runs() {
    let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", Arc::new(|| {}));
    let mut chat = Chat::default();
    chat.bridge = Some(bridge);
    // A command-line agent's tool call, as FigTools makes its requests.
    let remote = remote.gated();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = stop.clone();
    remote.set_wanted(Some(Arc::new(move || !flag.load(std::sync::atomic::Ordering::Relaxed))));
    let sender = remote.clone();
    let agent = std::thread::spawn(move || sender.request("engine.execute", json!({"command": "frame.create"})));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut requests = Vec::new();
    while requests.is_empty() && Instant::now() < deadline {
        requests = chat.take_bridge_calls(|| None, false);
        if requests.is_empty() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(requests.len(), 1, "queued for the window while the call was wanted");
    // Stop comes before the window runs it: the window's own check refuses it, before any pump.
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(!requests[0].state.start(), "the window does not start it");
    assert!(requests[0].is_cancelled(), "and skips it");
    chat.pump();
    let answer = agent.join().expect("the agent thread finished");
    assert_eq!(answer, Err(figcraft_agent::bridge::NOT_WANTED.to_string()));
    // And the call sends nothing more.
    assert_eq!(remote.request("engine.execute", json!({"command": "frame.create"})), Err(figcraft_agent::bridge::NOT_WANTED.to_string()));
    assert!(chat.take_bridge_calls(|| None, false).is_empty());
}

#[test]
fn an_approval_whose_call_stopped_waiting_leaves_and_the_others_stay() {
    let mut chat = Chat::default();
    let mut answers = Vec::new();
    for id in ["a", "b"] {
        let (reply, answer) = std::sync::mpsc::channel();
        answers.push(answer);
        chat.apply(ChatEvent::Permission { id: id.into(), name: "save_file".into(), args: json!({}), reason: "writes a file".into(), reply });
    }
    chat.apply(ChatEvent::PermissionExpired { id: "a".into() });
    assert_eq!(chat.approval_ids(), vec!["b"], "only the card still waited for stays");
}

#[test]
fn a_turn_with_saturated_token_counts_still_ends_with_its_stats() {
    let mut chat = Chat::default();
    // A program reported counts that saturated, in this turn and in one before it.
    for (before, now) in [((1, 0), (u64::MAX, 1)), ((u64::MAX, 0), (u64::MAX, 10))] {
        chat.started_turn(figcraft_agent::Usage { input: before.0, output: before.1 });
        chat.usage = figcraft_agent::Usage { input: now.0, output: now.1 };
        chat.entries.clear();
        chat.finish_turn(&figcraft_engine::Session::new());
        assert!(chat.entries.iter().any(|e| matches!(e, Entry::Stats { tokens, .. } if *tokens > 0)), "{before:?} -> {now:?}: the turn's stats");
    }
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
    chat.queue.push(("typed while it worked".into(), false));
    chat.list_conversations();
    let titles: Vec<&str> = chat.past.iter().map(|p| p.title.as_str()).collect();
    assert!(titles.contains(&"first request") && titles.contains(&"second request"), "{titles:?}");
    let first = chat.past.iter().find(|p| p.title == "first request").map(|p| p.key.clone()).expect("the first chat is listed");
    let second = chat.past.iter().find(|p| p.title == "second request").map(|p| p.key.clone()).expect("the second chat is listed");
    chat.switch_conversation(first);
    assert!(matches!(chat.entries.first(), Some(Entry::User(t)) if t == "first request"), "the old chat comes back");
    assert!(chat.queue.is_empty(), "the queued request waits for its own chat");
    chat.switch_conversation(second);
    assert_eq!(chat.queue, [("typed while it worked".to_string(), false)], "and is there again when that chat opens");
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

#[test]
fn the_tone_dial_asks_for_the_tone_and_length_it_is_set_to() {
    use crate::chat::{tone_label, tone_prompt, tone_step};
    // Casual and expanded, as the dial shows it and as the request asks it.
    let casual_long = [0.5, 0.5];
    assert_eq!(tone_label(casual_long), "Tone: casual, expanded");
    let ask = tone_prompt(casual_long);
    assert!(ask.contains("casual") && ask.contains("longer"), "{ask}");
    let ask = tone_prompt([-1.0, -1.0]);
    assert!(ask.contains("very formal") && ask.contains("shorter"), "{ask}");
    // Moving an axis changes the request; out-of-range values stay on the dial's ends.
    assert_ne!(tone_prompt([0.0, 0.0]), tone_prompt([0.0, 0.5]));
    assert_eq!(tone_step(5.0), tone_step(1.0));
    assert_eq!(tone_step(-5.0), tone_step(-1.0));
    assert_eq!(tone_step(f64::NAN), tone_step(0.0));
}

/// One frame of the tone dial alone, with these keys pressed; the rewrite request it sent, if any.
fn tone_frame(ctx: &egui::Context, tone: &mut [f64; 2], ready: bool, keys: &[egui::Key]) -> Option<crate::chat::Action> {
    use egui::{Event, Modifiers, Pos2, RawInput, Rect, vec2};
    let events = keys
        .iter()
        .flat_map(|k| [true, false].map(|pressed| Event::Key { key: *k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }))
        .collect();
    let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 400.0))), events, ..Default::default() };
    let mut picked = None;
    ctx.run_ui(input, |ui| {
        let t = crate::theme::Tokens::get(ui.ctx());
        picked = crate::chat::tone_dial(ui, &t, tone, ready);
    })
    .textures_delta
    .clear();
    picked
}

#[test]
fn the_tone_dial_is_set_by_arrow_keys_and_its_rewrite_is_reached_by_tab() {
    use crate::chat::{Action, tone_label};
    use egui::Key;
    let ctx = egui::Context::default();
    let mut tone = [0.0, 0.0];
    tone_frame(&ctx, &mut tone, true, &[]);
    // Tab reaches the formality slider; arrows pressed one after another all stay with it.
    tone_frame(&ctx, &mut tone, true, &[Key::Tab]);
    for _ in 0..5 {
        tone_frame(&ctx, &mut tone, true, &[Key::ArrowRight]);
    }
    let formality = tone[0];
    // Up right after Tab moves the length slider, and the presses after it stay there too: none of
    // them sends the keyboard up to the formality slider.
    tone_frame(&ctx, &mut tone, true, &[Key::Tab]);
    for _ in 0..5 {
        tone_frame(&ctx, &mut tone, true, &[Key::ArrowUp]);
    }
    assert_eq!(tone[0], formality, "the formality axis did not move");
    assert_eq!(tone_label(tone), "Tone: casual, expanded", "{tone:?}");
    // Tab goes on to the rewrite, and Enter sends it, as an edit in place.
    tone_frame(&ctx, &mut tone, true, &[Key::Tab]);
    let sent = (0..3).find_map(|_| tone_frame(&ctx, &mut tone, true, &[Key::Enter]));
    match sent {
        Some(Action::SendInPlace(text)) => assert!(text.contains("casual") && text.contains("longer"), "{text}"),
        _ => panic!("Enter on the rewrite sends the tone's request in place"),
    }
}

#[test]
fn without_a_model_the_tone_dial_offers_the_connection_instead_of_a_rewrite() {
    use egui::Key;
    let ctx = egui::Context::default();
    let mut tone = [0.5, 0.5];
    tone_frame(&ctx, &mut tone, false, &[]);
    for _ in 0..3 {
        tone_frame(&ctx, &mut tone, false, &[Key::Tab]);
    }
    let picked = (0..3).find_map(|_| tone_frame(&ctx, &mut tone, false, &[Key::Enter]));
    assert!(matches!(picked, Some(crate::chat::Action::OpenSettings)), "the row opens the connection settings");
}

#[test]
fn a_tone_rewrite_goes_as_one_version_whatever_the_versions_setting_says() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    app.chat.agents.variants = 3;
    let ctx = egui::Context::default();
    let ask = crate::chat::tone_prompt([0.5, 0.5]);
    crate::chat::send_in_place(&mut app, &ctx, ask.clone());
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    assert!(body.contains(&ask), "{body}");
    let versions = crate::chat::variant_instruction(3);
    let side_by_side = versions.trim().split(':').next().unwrap_or_default();
    assert!(!body.contains(side_by_side), "no side-by-side versions for an edit in place: {body}");
}

/// The tools a chat request `body` offers the model, by name.
fn offered_tools(body: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    v["tools"].as_array().into_iter().flatten().filter_map(|t| t.pointer("/function/name").and_then(|n| n.as_str()).map(str::to_string)).collect()
}

#[test]
fn in_developer_mode_the_agent_tab_sends_only_reading_tools_and_design_gives_them_back() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    app.chat.agents.variants = 3;
    let ctx = egui::Context::default();

    app.ui.right_tab = crate::RightTab::Inspect;
    crate::chat::send_in_place(&mut app, &ctx, "Give me the React code for the selection".into());
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    let tools = offered_tools(&body);
    assert!(tools.iter().any(|t| t == figcraft_agent::readonly::READ_TOOL), "{tools:?}");
    for editing in ["run_command", "batch", "create_node", "set_properties", "undo", "export", "save_file"] {
        assert!(!tools.iter().any(|t| t == editing), "{editing} is not offered in Developer Mode: {tools:?}");
    }

    // Back in Design, the next request has every tool again.
    app.chat.running = false;
    app.ui.right_tab = crate::RightTab::Design;
    crate::chat::send_in_place(&mut app, &ctx, "Make a card".into());
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the request reached the model");
    let tools = offered_tools(&body);
    assert!(tools.iter().any(|t| t == "run_command") && tools.iter().any(|t| t == "create_node"), "{tools:?}");
}

#[test]
fn try_again_on_a_developer_mode_request_still_reads_only_from_design() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.agents.providers.push(p);
    let ctx = egui::Context::default();
    let edits = |body: &str| offered_tools(body).iter().any(|t| t == "create_node");
    // The words of the last request in a chat request `body`.
    let asked = |body: &str| {
        let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
        let messages = v["messages"].as_array().cloned().unwrap_or_default();
        messages.iter().rev().find(|m| m["role"] == "user").map(|m| m["content"].to_string()).unwrap_or_default()
    };
    let ask = "What is this?";

    app.ui.right_tab = crate::RightTab::Inspect;
    crate::chat::send_in_place(&mut app, &ctx, ask.into());
    assert!(!edits(&received.recv_timeout(Duration::from_secs(10)).expect("the request")), "Developer Mode reads only");
    // It failed; the person is back in Design when they try again.
    app.chat.running = false;
    app.chat.entries.push(Entry::Error("the connection dropped".into()));
    let failed = app.chat.entries.len() - 1;
    app.ui.right_tab = crate::RightTab::Design;
    crate::chat::retry(&mut app, &ctx, failed);
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the retry");
    assert!(!edits(&body) && asked(&body).contains(ask), "sent in Developer Mode, it is tried again read-only: {:?}", offered_tools(&body));

    // A newer request, sent in Design, is not what the older error's Try again sends.
    app.chat.running = false;
    crate::chat::send_in_place(&mut app, &ctx, "Make a card".into());
    assert!(edits(&received.recv_timeout(Duration::from_secs(10)).expect("the Design request")), "a new Design request edits");
    app.chat.running = false;
    crate::chat::retry(&mut app, &ctx, failed);
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the older retry");
    assert!(!edits(&body) && asked(&body).contains(ask), "the failed request, read-only: {}", asked(&body));

    // The chat read back in a new run of the app (nothing of the sent request kept but the chat).
    app.chat.running = false;
    let saved = serde_json::to_string(&app.chat.entries).expect("saved");
    let mut reopened = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    reopened.chat.agents.providers = app.chat.agents.providers.clone();
    reopened.chat.entries = serde_json::from_str(&saved).expect("read back");
    crate::chat::retry(&mut reopened, &ctx, failed);
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the retry from history");
    assert!(!edits(&body) && asked(&body).contains(ask), "read back, it still reads only: {:?}", offered_tools(&body));
}

#[test]
fn a_developer_mode_request_at_the_saved_history_cutoff_is_retried_read_only() {
    let dir = std::env::temp_dir().join(format!("figcraft-chat-cutoff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    let ctx = egui::Context::default();
    let app_with_history = || {
        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.chat.agents.providers.push(p.clone());
        app.chat.chats_dir = Some(dir.clone());
        app.chat.doc_key = Some(crate::chat::slug("/work/handoff.figcraft"));
        app
    };
    let ask = "What is this?";

    let mut app = app_with_history();
    app.ui.right_tab = crate::RightTab::Inspect;
    crate::chat::send_in_place(&mut app, &ctx, ask.into());
    received.recv_timeout(Duration::from_secs(10)).expect("the request");
    app.chat.running = false;
    app.chat.entries.push(Entry::Error("the connection dropped".into()));
    // Enough after it that the saved history starts at the request, its mark just outside.
    let at = app.chat.entries.iter().rposition(|e| matches!(e, Entry::User(_))).expect("the request");
    while app.chat.entries.len() < at + 200 {
        app.chat.entries.push(Entry::Note("later".into()));
    }
    assert!(matches!(app.chat.entries[at - 1], Entry::ReadOnly), "marked as sent in Developer Mode");
    app.chat.save_entries();

    // Opened again in Design.
    let mut reopened = app_with_history();
    reopened.chat.entries = reopened.chat.load_entries();
    let failed = reopened.chat.entries.iter().position(|e| matches!(e, Entry::Error(_))).expect("the error is kept");
    crate::chat::retry(&mut reopened, &ctx, failed);
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the retry");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let last = v["messages"].as_array().and_then(|m| m.iter().rev().find(|m| m["role"] == "user")).map(|m| m["content"].to_string());
    assert!(last.is_some_and(|t| t.contains(ask)), "the request that failed is sent again");
    assert!(!offered_tools(&body).iter().any(|t| t == "create_node"), "read-only: {:?}", offered_tools(&body));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_queued_in_developer_mode_still_reads_only_when_it_goes_from_design() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    app.chat.ensure_loaded(None);
    app.chat.agents.providers.push(p);
    let ctx = crate::framework::headless_context();
    let draw = |app: &mut crate::FigApp| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::chat::panel(app, ui));
        out.textures_delta.clear();
    };
    let edits = |body: &str| offered_tools(body).iter().any(|t| t == "create_node");
    draw(&mut app);

    app.ui.right_tab = crate::RightTab::Inspect;
    crate::chat::send_in_place(&mut app, &ctx, "What is this?".into());
    assert!(!edits(&received.recv_timeout(Duration::from_secs(10)).expect("the first request")), "Developer Mode reads only");
    crate::chat::send_in_place(&mut app, &ctx, "And its code?".into());
    assert_eq!(app.chat.queue.len(), 1, "typed while the agent works: queued");

    // The window goes back to Design before the queued request leaves.
    app.ui.right_tab = crate::RightTab::Design;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.chat.queue.is_empty() && Instant::now() < deadline {
        draw(&mut app);
        std::thread::sleep(Duration::from_millis(5));
    }
    let body = received.recv_timeout(Duration::from_secs(10)).expect("the queued request");
    assert!(!edits(&body), "typed in Developer Mode, it still reads only: {:?}", offered_tools(&body));

    // A request typed in Design gets the editing tools.
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.chat.running && Instant::now() < deadline {
        draw(&mut app);
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::chat::send_in_place(&mut app, &ctx, "Make a card".into());
    assert!(edits(&received.recv_timeout(Duration::from_secs(10)).expect("the Design request")), "Design edits");
}

#[test]
fn a_turn_sent_from_a_separate_window_works_in_that_window_and_its_mode_whichever_has_focus() {
    let mut s = figcraft_engine::Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).expect("a file");
    }
    let mut app = crate::FigApp::new(s, Box::new(crate::NoServices));
    let (base, received) = stand_in(json!({"data": []})).expect("stand-in");
    let mut p = figcraft_agent::Provider::new("Stand-in", figcraft_agent::ApiKind::OpenAiCompletions, &base);
    p.model = "m".into();
    p.api_key = "k".into();
    // The settings are read (none here) before the connection is added, as the panel would.
    app.chat.ensure_loaded(None);
    app.chat.agents.providers.push(p);
    let ctx = crate::framework::headless_context();
    ctx.set_embed_viewports(false);
    let w = crate::control::handle(&mut app, &ctx, "window.new", &json!({"index": 0})).expect("a window")["window"].as_u64().expect("its id");
    let tab = |inspect: bool| if inspect { crate::RightTab::Inspect } else { crate::RightTab::Design };
    // One frame of the other window's Agent panel: it takes in the agent's answers and, once a
    // turn is over, sends the next queued request.
    let draw_other = |app: &mut crate::FigApp| {
        crate::windows::as_window(app, w, |app| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::chat::panel(app, ui));
            out.textures_delta.clear();
        });
    };
    // Draw the other window's panel until `done`, or give up.
    let draw_until = |app: &mut crate::FigApp, done: &dyn Fn(&crate::FigApp) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(app) && Instant::now() < deadline {
            draw_other(app);
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // The agent's live mode after the app's background work, which dispatches its calls.
    let live = |app: &mut crate::FigApp| {
        let _ = ctx.run_logic(&egui::RawInput::default(), |ctx| crate::control::background(app, ctx));
        app.chat.live_read_only
    };

    for other_inspects in [true, false] {
        app.ui.right_tab = tab(!other_inspects);
        crate::windows::as_window(&mut app, w, |app| app.ui.right_tab = tab(other_inspects));
        // The person works in the other window: its panel sends a request, and a follow-up typed
        // while the agent answers waits in the queue.
        app.windows.focused = w;
        draw_other(&mut app);
        crate::windows::as_window(&mut app, w, |app| crate::chat::send_in_place(app, &ctx, "What is this?".into()));
        received.recv_timeout(Duration::from_secs(10)).expect("the first request reached the model");
        crate::windows::as_window(&mut app, w, |app| crate::chat::send_in_place(app, &ctx, "And this one?".into()));
        assert_eq!(app.chat.queue.len(), 1, "the follow-up waits for the answer");

        // Focus moves to the main window; the other window's panel takes the answer in and sends
        // the follow-up.
        app.windows.focused = 0;
        draw_until(&mut app, &|app| app.chat.queue.is_empty());
        let body = received.recv_timeout(Duration::from_secs(10)).expect("the follow-up reached the model");
        assert_eq!(app.chat.window, Some(w), "the follow-up works in the window that sent it");
        let edits = offered_tools(&body).iter().any(|t| t == "create_node");
        assert_eq!(edits, !other_inspects, "its tools are that window's mode: {other_inspects}");
        assert_eq!(app.chat.live_read_only, other_inspects, "the agent's live mode is that window's from the start");
        assert_eq!(live(&mut app), other_inspects, "and polling keeps that window's mode, not the main window's");
        draw_until(&mut app, &|app| !app.chat.running);
    }
}

/// The folder picker answers `self.0`; the save dialog, the name it suggests in that folder.
struct Folder(std::path::PathBuf);

impl crate::Services for Folder {
    fn pick_folder(&mut self, _title: &str) -> crate::DialogFuture {
        Box::pin(std::future::ready(Some(self.0.clone())))
    }
    fn pick_save(&mut self, _title: &str, name: &str, _exts: &[&str]) -> crate::DialogFuture {
        Box::pin(std::future::ready(Some(self.0.join(name))))
    }
}

/// Two frames with export settings in the file in front, and the folder exports go to (empty).
fn two_assets(tag: &str) -> Option<(crate::FigApp, std::path::PathBuf, Vec<u64>)> {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = figcraft_engine::Session::new();
    let mut ids = Vec::new();
    for name in ["Logo", "Badge"] {
        let id = node(&mut s, json!({"type": "frame", "name": name, "width": 32, "height": 32}))?;
        s.execute("export.add", &json!({"ids": [id]})).ok()?;
        ids.push(id);
    }
    Some((crate::FigApp::new(s, Box::new(Folder(dir.clone()))), dir, ids))
}

/// The agent offers the assets in and under `ids` in the file in front, as `offer_export` does in
/// a turn: the card's index.
fn offer(app: &mut crate::FigApp, ids: &[u64]) -> Option<usize> {
    let listed = app.session.execute("inspect.assets", &json!({"ids": ids})).ok()?;
    let assets: Vec<figcraft_agent::readonly::OfferedAsset> = serde_json::from_value(listed["assets"].clone()).ok()?;
    app.chat.begin_turn(&app.session);
    app.chat.apply(figcraft_agent::ChatEvent::ExportOffer(figcraft_agent::readonly::Offer { assets, roots: ids.to_vec() }));
    // As the frame that shows it does.
    crate::chat::bind_offers(app);
    app.chat.entries.iter().rposition(|e| matches!(e, Entry::Exports { .. }))
}

/// Add, in the file in front, frames like `two_assets` makes, with ids that overlap its own.
fn same_layers(app: &mut crate::FigApp) -> Option<()> {
    for name in ["Logo", "Badge"] {
        let id = node(&mut app.session, json!({"type": "frame", "name": name, "width": 32, "height": 32}))?;
        app.session.execute("export.add", &json!({"ids": [id]})).ok()?;
    }
    Some(())
}

fn files_in(dir: &std::path::Path) -> usize {
    std::fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn offered_assets_are_written_only_when_the_person_exports_them() {
    let (mut app, dir, ids) = two_assets("click").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    assert!(!dir.exists(), "nothing is written by the offer");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 2, "Export writes both into the folder picked");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_offer_exports_nothing_from_another_file_with_the_same_layer_ids() {
    let (mut app, dir, ids) = two_assets("other-file").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    // Another file in front, holding layers with the same ids and export settings of its own.
    app.session.execute("file.new", &json!({})).expect("a new file");
    for name in ["Logo", "Badge"] {
        let id = node(&mut app.session, json!({"type": "frame", "name": name, "width": 32, "height": 32})).expect("a frame");
        app.session.execute("export.add", &json!({"ids": [id]})).expect("an export setting");
    }
    assert!(ids.iter().all(|id| app.session.doc().is_ok_and(|d| d.contains(figcraft_doc::NodeId(*id)))), "the ids overlap");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "nothing is exported from the wrong file");
    assert!(app.chat.error.is_some(), "and the panel says why");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_asset_added_after_the_offer_is_shown_before_anything_is_exported() {
    let (mut app, dir, ids) = two_assets("changed").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    // An image-sized icon frame added under an offered frame, with an export setting of its own.
    let inner = node(&mut app.session, json!({"type": "frame", "name": "Inner", "parent": ids[0], "width": 8, "height": 8})).expect("a child");
    app.session.execute("export.add", &json!({"ids": [inner]})).expect("an export setting");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the list changed: nothing is written");
    let listed = match &app.chat.entries[i] {
        Entry::Exports { assets, .. } => assets.iter().map(|a| a.id).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert!(listed.contains(&inner), "the card now lists it: {listed:?}");

    // Confirmed again, the refreshed list is what is written.
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 3, "every listed asset, the new one included");
    assert!(app.chat.error.is_none(), "the request to click again is gone: {:?}", app.chat.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_offer_made_on_a_frame_without_export_settings_refreshes_when_another_child_gains_one() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-parent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = figcraft_engine::Session::new();
    let frame = node(&mut s, json!({"type": "frame", "name": "Card", "width": 100, "height": 100})).expect("a frame");
    let mut children = Vec::new();
    for name in ["Logo", "Badge"] {
        children.push(node(&mut s, json!({"type": "frame", "name": name, "parent": frame, "width": 20, "height": 20})).expect("a child"));
    }
    s.execute("export.add", &json!({"ids": [children[0]]})).expect("an export setting");
    let mut app = crate::FigApp::new(s, Box::new(Folder(dir.clone())));
    // The agent looked in the frame: one asset under it.
    let i = offer(&mut app, &[frame]).expect("the offer is a card");
    assert_eq!(card_rows(&app, i).len(), 1);

    app.session.execute("export.add", &json!({"ids": [children[1]]})).expect("a second asset under the frame");
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert!(!dir.exists() || files_in(&dir) == 0, "the list changed: nothing is written");
    assert_eq!(card_rows(&app, i).len(), 2, "the card lists both: {:?}", card_rows(&app, i));

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 2, "the confirmed list is written whole");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_layer_remade_under_the_offered_id_needs_a_fresh_confirmation() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-remade-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(Folder(dir.clone())));
    let make = |app: &mut crate::FigApp| {
        let id = node(&mut app.session, json!({"type": "frame", "name": "Logo", "width": 32, "height": 32}))?;
        app.session.execute("export.add", &json!({"ids": [id]})).ok()?;
        Some(id)
    };
    let id = make(&mut app).expect("an asset");
    let i = offer(&mut app, &[id]).expect("the offer is a card");
    // Undone, and made again: the same id, name and setting, but another layer.
    for _ in 0..2 {
        app.session.execute("edit.undo", &json!({})).expect("undone");
    }
    assert_eq!(make(&mut app), Some(id), "the id is reused");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the confirmed layer is gone: nothing is written");
    assert!(app.chat.error.is_some(), "and the panel says why");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_switched_to_while_the_picker_is_open_stops_the_export() {
    // Several files (a folder picker) and one file (a save dialog).
    for several in [true, false] {
        let (mut app, dir, ids) = two_assets(if several { "switch-folder" } else { "switch-save" }).expect("a file with two assets");
        let ids = if several { ids } else { ids[..1].to_vec() };
        std::fs::create_dir_all(&dir).expect("a folder");
        let i = offer(&mut app, &ids).expect("the offer is a card");
        crate::chat::export_offered(&mut app, i);
        // The picker is open: the person brings another file to the front.
        app.session.execute("file.new", &json!({})).expect("another file in front");
        let front = app.session.ds().map(|d| d.uid).ok();
        app.poll_dialog(&egui::Context::default());
        assert_eq!(files_in(&dir), 0, "{several}: nothing is written from a file no longer in front");
        assert!(app.chat.error.is_some(), "{several}: and the panel says why");
        assert_eq!(app.session.ds().map(|d| d.uid).ok(), front, "{several}: the file in front stays");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_card_with_one_layer_deleted_exports_the_rest_once_confirmed_again() {
    let (mut app, dir, mut ids) = two_assets("one-gone").expect("a file with two assets");
    let third = node(&mut app.session, json!({"type": "frame", "name": "Mark", "width": 32, "height": 32})).expect("a third frame");
    app.session.execute("export.add", &json!({"ids": [third]})).expect("an export setting");
    ids.push(third);
    let i = offer(&mut app, &ids).expect("the offer is a card");
    app.session.execute("edit.delete", &json!({"ids": [ids[0]]})).expect("one deleted");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the list changed: nothing is written");
    assert_eq!(card_rows(&app, i).len(), 2, "the card lists the two left: {:?}", card_rows(&app, i));

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 2, "confirmed again, both are written: {:?}", app.chat.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_empty_layer_deleted_while_the_folder_picker_is_open_leaves_the_confirmed_files_to_export() {
    let (mut app, dir, mut ids) = two_assets("empty-gone").expect("a file with two assets");
    let empty = node(&mut app.session, json!({"type": "frame", "name": "Spacer", "width": 32, "height": 32})).expect("a frame with no assets");
    ids.push(empty);
    let i = offer(&mut app, &ids).expect("the offer is a card");
    crate::chat::export_offered(&mut app, i);
    // The picker is open: the empty frame is deleted. The files are the same.
    app.session.execute("edit.delete", &json!({"ids": [empty]})).expect("deleted");
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 2, "both confirmed files are written: {:?}", app.chat.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_confirmed_export_leaves_a_message_shown_while_its_picker_was_open() {
    let (mut app, dir, ids) = two_assets("other-message").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    crate::chat::export_offered(&mut app, i);
    // The picker is open: an attachment fails meanwhile.
    app.chat.error = Some("Can't read photo.png".into());
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 2, "the export goes ahead");
    assert_eq!(app.chat.error.as_deref(), Some("Can't read photo.png"), "and the attachment's message stays");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_card_whose_layers_are_gone_offers_no_export() {
    let (mut app, dir, ids) = two_assets("gone").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    app.session.execute("edit.delete", &json!({"ids": ids})).expect("deleted");
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "nothing is written");
    assert!(card_rows(&app, i).is_empty(), "the card lists nothing to export: {:?}", card_rows(&app, i));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_answer_is_not_undone_or_redone_from_developer_mode() {
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.chat.begin_turn(&app.session);
    agent_node(&mut app.chat, &mut app.session, json!({"type": "rectangle", "width": 20, "height": 20})).expect("created");
    app.chat.apply(ChatEvent::Done { stopped: false });
    app.chat.finish_turn(&app.session);
    let at = app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("a changes line");

    // Undo, then Redo: each refused in Developer Mode, and working again back in Design.
    for undo in [true, false] {
        let before = app.session.undo_depth();
        app.ui.right_tab = crate::RightTab::Inspect;
        crate::chat::undo_changes(&mut app, at, undo);
        assert_eq!(app.session.undo_depth(), before, "{undo}: Developer Mode leaves the file and its history as they are");
        assert!(!app.chat.can_undo(at) && !app.chat.can_redo(at), "{undo}: and offers neither");
        app.ui.right_tab = crate::RightTab::Design;
        crate::chat::undo_changes(&mut app, at, undo);
        assert_ne!(app.session.undo_depth(), before, "{undo}: in Design it works");
    }
}

#[test]
fn a_window_capture_is_pinned_to_the_turns_file() {
    let mut s = figcraft_engine::Session::empty();
    for n in ["A", "B"] {
        s.execute("file.new", &json!({"name": n})).expect("a file");
    }
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.session.active = 0;
    let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", Arc::new(|| {}));
    u.app.chat.bridge = Some(bridge);
    u.app.chat.begin_turn(&u.app.session);
    let a = u.app.chat.document.expect("the turn's file");
    // The person switches to B before the capture reaches the window.
    u.app.session.active = 1;
    let agent = std::thread::spawn(move || {
        let render = remote.request("ui.render", json!({}));
        let shot = remote.request("ui.screenshot", json!({}));
        (render, shot)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while !agent.is_finished() && Instant::now() < deadline {
        let calls = u.app.chat.take_bridge_calls(|| None, false);
        for c in &calls {
            assert_eq!(c.params["document"], json!(a), "{} reads the turn's file", c.method);
        }
        u.app.control_queue.extend(calls);
        u.frame(vec![]);
        u.app.chat.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(agent.is_finished(), "both calls were answered");
    let (_, shot) = agent.join().expect("the agent thread");
    assert!(shot.is_err(), "a capture of B is not handed to A's conversation: {shot:?}");
}

/// The file names an export into `dir` wrote.
fn names_in(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default()
}

/// The rows the card at entry `i` shows.
fn card_rows(app: &crate::FigApp, i: usize) -> Vec<String> {
    match &app.chat.entries[i] {
        Entry::Exports { assets, jobs, .. } => crate::chat::offer_rows(assets, jobs.as_deref()),
        _ => Vec::new(),
    }
}

#[test]
fn one_offered_file_shows_the_name_its_save_dialog_suggests_and_waits_for_a_change_made_while_it_is_open() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-one-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a folder");
    let mut s = figcraft_engine::Session::new();
    let id = node(&mut s, json!({"type": "frame", "name": "Icons/Search", "width": 24, "height": 24})).expect("a frame");
    s.execute("export.add", &json!({"ids": [id]})).expect("an export setting");
    let mut app = crate::FigApp::new(s, Box::new(Folder(dir.clone())));
    let i = offer(&mut app, &[id]).expect("the offer is a card");
    let rows = card_rows(&app, i);
    assert!(rows.len() == 1 && rows[0].starts_with("Search.png") && !rows[0].contains("Icons/"), "the dialog's name: {rows:?}");

    // The save dialog is open: the setting changes.
    crate::chat::export_offered(&mut app, i);
    app.session.execute("export.update", &json!({"ids": [id], "index": 0, "format": "svg"})).expect("another format");
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the confirmed file is no longer what it writes: nothing is written");
    assert!(app.chat.error.is_some(), "and the panel says why");
    assert!(card_rows(&app, i)[0].starts_with("Search.svg"), "the card shows the new file: {:?}", card_rows(&app, i));

    // Confirmed again, it is written under the name shown.
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(names_in(&dir), vec!["Search.svg".to_string()]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_refreshed_offer_listed_out_of_order_keeps_its_files_and_their_repeat_numbers() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = figcraft_engine::Session::new();
    let mut ids = Vec::new();
    for _ in 0..2 {
        // Two layers whose files share a name: one of them is numbered.
        let id = node(&mut s, json!({"type": "frame", "name": "Logo", "width": 32, "height": 32})).expect("a frame");
        s.execute("export.add", &json!({"ids": [id]})).expect("an export setting");
        ids.push(id);
    }
    let mut app = crate::FigApp::new(s, Box::new(Folder(dir.clone())));
    // The agent lists them out of id order.
    let i = offer(&mut app, &[ids[1], ids[0]]).expect("the offer is a card");
    let inner = node(&mut app.session, json!({"type": "frame", "name": "Inner", "parent": ids[0], "width": 8, "height": 8})).expect("a child");
    app.session.execute("export.add", &json!({"ids": [inner]})).expect("an export setting");
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the list changed: shown again first");

    // One more click writes the refreshed list, without asking again, under the names shown.
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    let mut written = names_in(&dir);
    written.sort();
    let mut shown: Vec<String> = card_rows(&app, i).iter().filter_map(|r| r.split(" · ").next().map(str::to_string)).collect();
    shown.sort();
    assert_eq!(written, shown, "error: {:?}", app.chat.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_older_layer_nested_in_an_offered_frame_keeps_the_refreshed_file_names() {
    let dir = std::env::temp_dir().join(format!("figcraft-agent-offer-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut s = figcraft_engine::Session::new();
    // A layer made before the frame it ends up in, named like the offered assets.
    let older = node(&mut s, json!({"type": "frame", "name": "Logo", "width": 8, "height": 8})).expect("a layer");
    let mut offered = Vec::new();
    for _ in 0..2 {
        let id = node(&mut s, json!({"type": "frame", "name": "Logo", "width": 32, "height": 32})).expect("a frame");
        s.execute("export.add", &json!({"ids": [id]})).expect("an export setting");
        offered.push(id);
    }
    s.execute("node.reparent", &json!({"ids": [older], "parent": offered[0]})).expect("moved into the first frame");
    assert!(older < offered[0], "the nested layer is the older one");
    let mut app = crate::FigApp::new(s, Box::new(Folder(dir.clone())));
    let i = offer(&mut app, &offered).expect("the offer is a card");

    // It gains an export setting: the card is shown again, with it.
    app.session.execute("export.add", &json!({"ids": [older]})).expect("an export setting");
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the list changed: shown again first");
    assert_eq!(card_rows(&app, i).len(), 3, "{:?}", card_rows(&app, i));

    // One more click writes it, without asking again, each file under the name the card showed.
    app.chat.error = None;
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    let mut written = names_in(&dir);
    written.sort();
    let mut shown: Vec<String> = card_rows(&app, i).iter().filter_map(|r| r.split(" · ").next().map(str::to_string)).collect();
    shown.sort();
    assert_eq!(written, shown, "error: {:?}", app.chat.error);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_new_file_suffix_is_shown_again_before_anything_is_exported() {
    let (mut app, dir, ids) = two_assets("suffix").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    let shown = |app: &crate::FigApp| match &app.chat.entries[i] {
        Entry::Exports { assets, jobs, .. } => crate::chat::offer_rows(assets, jobs.as_deref()),
        _ => Vec::new(),
    };
    assert!(shown(&app).iter().all(|r| !r.contains("-dark")), "{:?}", shown(&app));
    // The same assets and formats, written under other names.
    app.session.execute("export.update", &json!({"ids": [ids[0]], "index": 0, "suffix": "-dark"})).expect("a new suffix");

    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "the file names changed: nothing is written");
    assert!(app.chat.error.is_some(), "and the panel says why");
    // The card shows the name the next click writes.
    assert!(shown(&app).iter().any(|r| r.contains("-dark")), "{:?}", shown(&app));

    // Confirmed again, the files carry the new name.
    crate::chat::export_offered(&mut app, i);
    app.poll_dialog(&egui::Context::default());
    assert!(names_in(&dir).iter().any(|f| f.contains("-dark")), "{:?}", names_in(&dir));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_asset_added_while_the_folder_picker_is_open_stops_the_export() {
    let (mut app, dir, ids) = two_assets("picker").expect("a file with two assets");
    let i = offer(&mut app, &ids).expect("the offer is a card");
    crate::chat::export_offered(&mut app, i);
    // The picker is open: an asset appears under an offered frame.
    let inner = node(&mut app.session, json!({"type": "frame", "name": "Inner", "parent": ids[0], "width": 8, "height": 8})).expect("a child");
    app.session.execute("export.add", &json!({"ids": [inner]})).expect("an export setting");
    app.poll_dialog(&egui::Context::default());
    assert_eq!(files_in(&dir), 0, "nothing is written once the folder is picked");
    let listed = match &app.chat.entries[i] {
        Entry::Exports { assets, .. } => assets.iter().map(|a| a.id).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    assert!(listed.contains(&inner), "the card shows the new list to confirm: {listed:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_list_read_back_from_history_is_not_exported_from_a_file_of_the_same_name() {
    let (mut app, dir, ids) = two_assets("history").expect("a file with two assets");
    offer(&mut app, &ids).expect("the offer is a card");
    let name = app.session.doc().map(|d| d.name.clone()).expect("a file");
    // Another unsaved file of the same name, with layers of the same ids and export settings.
    app.session.execute("file.new", &json!({"name": name})).expect("a new file");
    same_layers(&mut app).expect("layers in the new file");
    assert!(ids.iter().all(|id| app.session.doc().is_ok_and(|d| d.contains(figcraft_doc::NodeId(*id)))), "the ids overlap");

    // The conversation as it is saved and read back.
    let saved = serde_json::to_string(&app.chat.entries).expect("saved");
    app.chat.entries = serde_json::from_str(&saved).expect("read back");
    crate::chat::bind_offers(&mut app);
    let i = app.chat.entries.iter().rposition(|e| matches!(e, Entry::Exports { .. })).expect("the card is read back");
    for front in [1, 0] {
        app.session.execute("doc.switch", &json!({"index": front})).expect("a file in front");
        crate::chat::export_offered(&mut app, i);
        app.poll_dialog(&egui::Context::default());
        assert_eq!(files_in(&dir), 0, "file {front}: nothing is written without a fresh offer");
        assert!(app.chat.error.is_some(), "and the panel says why");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_window_refuses_an_edit_for_a_developer_mode_turn_whatever_the_agent_tab_shows() {
    // `developer_mode` / `turn` / whether the edit reaches the control queue.
    for (developer_mode, turn, runs) in [(true, false, false), (false, true, false), (false, false, true)] {
        let (bridge, remote) = figcraft_agent::bridge::pair("Test Agent", Arc::new(|| {}));
        let mut chat = Chat::default();
        chat.bridge = Some(bridge);
        chat.running = true;
        chat.turn_read_only = turn;
        let agent = std::thread::spawn(move || remote.request("engine.execute", json!({"command": "node.create", "params": {"type": "frame"}})));
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut requests = Vec::new();
        while requests.is_empty() && !agent.is_finished() && Instant::now() < deadline {
            requests = chat.take_bridge_calls(|| None, developer_mode);
            std::thread::sleep(Duration::from_millis(2));
        }
        // The panel was never drawn: the agent's own flag still follows the window.
        assert_eq!(chat.live_read_only, developer_mode);
        if runs {
            assert_eq!(requests.len(), 1, "outside Developer Mode the call runs");
            // Unanswered: the agent thread is let go.
            drop(requests);
            chat.pump();
        } else {
            assert!(requests.is_empty(), "{developer_mode} {turn}: the edit is not run");
            let answer = agent.join().expect("the agent thread");
            assert!(answer.is_err_and(|e| e.contains("Developer Mode only inspects")), "and the agent is told why");
        }
    }
}

#[test]
fn inspect_code_is_kept_whole_in_the_conversation() {
    let mut chat = Chat::default();
    let code = "export function Card() {}\n".repeat(5_000);
    chat.apply(figcraft_agent::ChatEvent::Code { language: "react".into(), code: code.clone() });
    assert!(matches!(chat.entries.last(), Some(Entry::Code { code: c, .. }) if *c == code), "the block holds the code as Inspect made it");
}

fn model_chip_press(u: &mut crate::layers_drag_tests::Ui, key: egui::Key) {
    for pressed in [true, false] {
        u.frame_with(
            vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE }],
            egui::Modifiers::NONE,
        );
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

fn model_chip_nodes(u: &mut crate::layers_drag_tests::Ui) -> Vec<egui::accesskit::Node> {
    u.frame_output(vec![]).platform_output.accesskit_update.map(|up| up.nodes.into_iter().map(|(_, n)| n).collect()).unwrap_or_default()
}

fn model_chip_node(u: &mut crate::layers_drag_tests::Ui) -> Option<egui::accesskit::Node> {
    use egui::accesskit::{HasPopup, Role};
    model_chip_nodes(u)
        .into_iter()
        .find(|n| n.role() == Role::Button && n.has_popup() == Some(HasPopup::Menu) && n.label().is_some_and(|l| l.starts_with("Model:")))
}

fn model_chip_step_to(u: &mut crate::layers_drag_tests::Ui, target: &str) -> bool {
    for _ in 0..10 {
        if crate::a11y::focused_name(&u.ctx) == target {
            return true;
        }
        model_chip_press(u, egui::Key::ArrowDown);
    }
    false
}

fn model_chip_widget_id(u: &crate::layers_drag_tests::Ui, c: &egui::accesskit::Node) -> Option<egui::Id> {
    let chip_pos = crate::plugins_browse_tests::centre(c);
    u.ctx.viewport(|v| {
        v.prev_pass.widgets.get_layer(egui::LayerId::background()).find(|w| w.rect.contains(chip_pos) && w.sense.is_focusable()).map(|w| w.id)
    })
}

fn open_model_chip_menu(u: &mut crate::layers_drag_tests::Ui) -> Result<(), &'static str> {
    let chip = model_chip_node(u).ok_or("model chip button missing")?;
    let chip_id = model_chip_widget_id(u, &chip).ok_or("model chip widget id missing")?;
    u.app.ui.nav.keyboard = true;
    u.ctx.memory_mut(|m| m.request_focus(chip_id));
    u.frame(vec![]);
    model_chip_press(u, egui::Key::Enter);
    if egui::Popup::is_any_open(&u.ctx) { Ok(()) } else { Err("model chip popup did not open") }
}

fn find_menu_item<'a>(nodes: &'a [egui::accesskit::Node], name: &str) -> Option<&'a egui::accesskit::Node> {
    nodes.iter().find(|n| n.label() == Some(name))
}

fn model_chip_ui(provider: figcraft_agent::config::Provider) -> crate::layers_drag_tests::Ui {
    let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
    u.app.chat.ensure_loaded(None);
    u.app.chat.agents.providers = vec![provider];
    u.app.chat.agents.active = 0;
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.app.ui.open_left_panel();
    u.app.chat.settings_open = false;
    u.ctx.enable_accesskit();
    for _ in 0..5 {
        u.frame(vec![]);
    }
    u
}

fn assert_chip_expanded(u: &mut crate::layers_drag_tests::Ui, expected: bool, ctx: &str) {
    assert_eq!(model_chip_node(u).and_then(|n| n.is_expanded()), Some(expected), "{ctx}");
}

fn assert_chip_closed_and_focused(u: &mut crate::layers_drag_tests::Ui, chip_id: egui::Id, ctx: &str) {
    assert!(!egui::Popup::is_any_open(&u.ctx), "{ctx}: popup should be closed");
    assert_chip_expanded(u, false, ctx);
    let chip_focus = crate::a11y::focused_name(&u.ctx);
    assert!(chip_focus.starts_with("Model:"), "{ctx}: focus should return to model chip (got {chip_focus:?})");
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(chip_id), "{ctx}: egui focus should return to chip widget");
}

fn assert_row_expanded(nodes: &[egui::accesskit::Node], name: &str, expected: Option<bool>, ctx: &str) {
    assert_eq!(find_menu_item(nodes, name).and_then(|n| n.is_expanded()), expected, "{ctx}: {name}");
}

fn assert_submenu_state(u: &mut crate::layers_drag_tests::Ui, parent: &str, open: bool, ctx: &str) -> Vec<egui::accesskit::Node> {
    let nodes = model_chip_nodes(u);
    assert_eq!(nodes.iter().any(|n| n.label() == Some("Thinking effort")), open, "{ctx}: submenu header");
    assert_row_expanded(&nodes, parent, Some(open), ctx);
    nodes
}

fn assert_chip_label(u: &mut crate::layers_drag_tests::Ui, model: &str, effort: Option<&str>, ctx: &str) {
    let label = model_chip_node(u).and_then(|c| c.label().map(str::to_string)).unwrap_or_default();
    let effort_ok = match effort {
        Some(e) => label.contains(e),
        None => !label.contains("Auto"),
    };
    assert!(!label.is_empty() && label.contains(model) && effort_ok, "{ctx}: {label:?}");
}

fn move_pointer_to(u: &mut crate::layers_drag_tests::Ui, pos: egui::Pos2) {
    u.frame(vec![egui::Event::PointerMoved(pos)]);
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

#[test]
fn model_chip_exposes_per_model_thinking_effort_submenus() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role, Toggled};
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut openai = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
    openai.models = vec!["gpt-4.1".into(), "gpt-5.5".into(), "gpt-6.1-sol".into(), "gpt-5-mini".into()];
    openai.model = "gpt-5.5".into();
    openai.reasoning = Reasoning::Medium;
    let mut u = model_chip_ui(openai);

    let c = model_chip_node(&mut u).expect("model chip button");
    assert_eq!(c.is_expanded(), Some(false), "closed model chip should report collapsed");
    let chip_id = model_chip_widget_id(&u, &c).expect("chip id");
    assert_chip_label(&mut u, "gpt-5.5", Some("Medium"), "initial chip");

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "initial open");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5.5", "opening the model menu must focus the active model even when it is not the first row");
    assert_chip_expanded(&mut u, true, "open model chip");
    let open_nodes = model_chip_nodes(&mut u);
    let direct_row = find_menu_item(&open_nodes, "gpt-4.1").expect("gpt-4.1 row");
    assert_eq!((direct_row.role(), direct_row.toggled(), direct_row.is_expanded()), (Role::MenuItemCheckBox, Some(Toggled::False), None));
    assert_ne!(direct_row.has_popup(), Some(HasPopup::Menu), "gpt-4.1 must stay a direct choice without a submenu");
    for name in ["gpt-5.5", "gpt-6.1-sol", "gpt-5-mini"] {
        let row = find_menu_item(&open_nodes, name).expect("submenu row");
        assert_eq!((row.role(), row.has_popup(), row.is_expanded()), (Role::MenuItem, Some(HasPopup::Menu), Some(false)), "{name}");
    }
    let current_desc = find_menu_item(&open_nodes, "gpt-5.5").and_then(|n| n.description()).unwrap_or_default();
    assert!(
        current_desc.contains("Medium") && current_desc.contains("In use"),
        "active row description should name effort and state: {current_desc:?}"
    );

    // Open gpt-6.1-sol's submenu and verify unsupported "None" is omitted, then Escape back to
    // the parent row and second Escape back to the model chip.
    assert!(model_chip_step_to(&mut u, "gpt-6.1-sol"), "ArrowDown should reach gpt-6.1-sol");
    model_chip_press(&mut u, Key::ArrowRight);
    let sol_sub = assert_submenu_state(&mut u, "gpt-6.1-sol", true, "open gpt-6.1-sol submenu");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Auto", "ArrowRight should move focus into gpt-6.1-sol submenu immediately");
    assert_row_expanded(&sol_sub, "gpt-5.5", Some(false), "closed sibling submenu");
    assert_chip_expanded(&mut u, true, "chip while submenu open");
    assert!(sol_sub.iter().any(|n| n.label() == Some("High")), "gpt-6.1-sol submenu should offer High");
    assert!(!sol_sub.iter().any(|n| n.label() == Some("None")), "gpt-6.1-sol submenu must omit unsupported None");
    model_chip_press(&mut u, Key::Escape);
    assert!(egui::Popup::is_any_open(&u.ctx), "first Escape should close only the submenu");
    assert_submenu_state(&mut u, "gpt-6.1-sol", false, "after first Escape");
    assert_chip_expanded(&mut u, true, "chip while parent menu open");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-6.1-sol", "Escape should return focus to the parent model row");
    model_chip_press(&mut u, Key::Escape);
    assert_chip_closed_and_focused(&mut u, chip_id, "after second Escape");

    // Re-open with bare Enter to prove the chip held focus, open gpt-5-mini's submenu, select High,
    // and verify atomic update + popup close + focus return.
    model_chip_press(&mut u, Key::Enter);
    assert!(egui::Popup::is_any_open(&u.ctx), "bare Enter should reopen menu because chip held focus");
    assert!(model_chip_step_to(&mut u, "gpt-5-mini"), "ArrowDown should reach gpt-5-mini (at {:?})", crate::a11y::focused_name(&u.ctx));
    model_chip_press(&mut u, Key::ArrowRight);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "after ArrowRight on gpt-5-mini");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Auto", "ArrowRight should move focus into gpt-5-mini submenu immediately");
    assert!(model_chip_step_to(&mut u, "High"), "ArrowDown should reach High (at {:?})", crate::a11y::focused_name(&u.ctx));
    model_chip_press(&mut u, Key::Enter);
    assert_chip_closed_and_focused(&mut u, chip_id, "after selecting High");
    let active = u.app.chat.agents.active().expect("active provider");
    assert_eq!((active.model.as_str(), active.reasoning), ("gpt-5-mini", Reasoning::High));
    assert_chip_label(&mut u, "gpt-5-mini", Some("High"), "after selecting High");

    // Re-open with bare Enter, verify initial focus is gpt-5-mini and High is checked inside its
    // submenu, then select Auto to drop effort suffix and verify focus returns to the chip.
    model_chip_press(&mut u, Key::Enter);
    assert!(egui::Popup::is_any_open(&u.ctx), "bare Enter should reopen menu after selecting High");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5-mini", "reopening menu should focus active model gpt-5-mini");
    assert_chip_expanded(&mut u, true, "after reopen");
    model_chip_press(&mut u, Key::ArrowRight);
    let sub_nodes = assert_submenu_state(&mut u, "gpt-5-mini", true, "reopened gpt-5-mini submenu");
    let high_item = find_menu_item(&sub_nodes, "High").expect("High choice");
    assert_eq!((high_item.role(), high_item.toggled()), (Role::MenuItemCheckBox, Some(Toggled::True)));
    assert!(model_chip_step_to(&mut u, "Auto"), "should reach Auto");
    model_chip_press(&mut u, Key::Enter);
    assert_chip_closed_and_focused(&mut u, chip_id, "after selecting Auto");
    assert_eq!(u.app.chat.agents.active().expect("active provider").reasoning, Reasoning::Auto);
    assert_chip_label(&mut u, "gpt-5-mini", None, "after selecting Auto");
}

#[test]
fn model_chip_opens_with_space_and_enters_submenu_with_enter() {
    use egui::Key;
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut openai = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
    openai.models = vec!["gpt-4.1".into(), "gpt-5.5".into(), "gpt-5-mini".into()];
    openai.model = "gpt-5.5".into();
    openai.reasoning = Reasoning::Medium;
    let mut u = model_chip_ui(openai);

    let chip_id = model_chip_node(&mut u).and_then(|c| model_chip_widget_id(&u, &c));
    let Some(chip_id) = chip_id else {
        panic!("model chip widget id missing");
    };
    u.app.ui.nav.keyboard = true;
    u.ctx.memory_mut(|m| m.request_focus(chip_id));
    u.frame(vec![]);

    model_chip_press(&mut u, Key::Space);
    assert!(egui::Popup::is_any_open(&u.ctx), "Space should open the model chip menu");
    assert_chip_expanded(&mut u, true, "after Space");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5.5", "Space should immediately focus active model");

    model_chip_press(&mut u, Key::ArrowRight);
    assert_submenu_state(&mut u, "gpt-5.5", true, "after ArrowRight");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Auto", "ArrowRight should immediately focus first effort item");
    model_chip_press(&mut u, Key::Escape);
    assert_submenu_state(&mut u, "gpt-5.5", false, "after Escape from ArrowRight submenu");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5.5", "Escape should return focus to parent row");

    model_chip_press(&mut u, Key::Enter);
    assert_submenu_state(&mut u, "gpt-5.5", true, "after Enter on submenu row");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Auto", "Enter should immediately focus first effort item");
    model_chip_press(&mut u, Key::Escape);
    assert_submenu_state(&mut u, "gpt-5.5", false, "after Escape from Enter submenu");
    model_chip_press(&mut u, Key::Escape);
    assert_chip_closed_and_focused(&mut u, chip_id, "after closing menu opened with Space");
}

#[test]
fn model_chip_navigates_up_and_down_in_model_menu_and_effort_submenu() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role};
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut openrouter = Provider::new("OpenRouter", ApiKind::OpenAiCompletions, "https://openrouter.ai/api/v1");
    openrouter.models = vec!["qwen/qwen3-coder".into(), "anthropic/claude-sonnet-5.6".into(), "openai/gpt-5.5".into()];
    openrouter.model = "openai/gpt-5.5".into();
    openrouter.reasoning = Reasoning::High;
    let mut u = model_chip_ui(openrouter);

    let chip_id = model_chip_node(&mut u).and_then(|c| model_chip_widget_id(&u, &c));
    assert!(chip_id.is_some(), "model chip widget id missing");
    let Some(chip_id) = chip_id else { return };
    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open model menu");
    let open_nodes = model_chip_nodes(&mut u);
    let coder = find_menu_item(&open_nodes, "qwen/qwen3-coder");
    assert_eq!(coder.map(egui::accesskit::Node::role), Some(Role::MenuItemCheckBox));
    assert_ne!(coder.and_then(egui::accesskit::Node::has_popup), Some(HasPopup::Menu));
    for name in ["anthropic/claude-sonnet-5.6", "openai/gpt-5.5"] {
        assert_eq!(find_menu_item(&open_nodes, name).and_then(egui::accesskit::Node::has_popup), Some(HasPopup::Menu), "{name}");
    }

    assert_eq!(crate::a11y::focused_name(&u.ctx), "openai/gpt-5.5", "initial focus should land on active last row");
    for (key, expected) in
        [(Key::ArrowUp, "anthropic/claude-sonnet-5.6"), (Key::ArrowUp, "qwen/qwen3-coder"), (Key::ArrowDown, "anthropic/claude-sonnet-5.6")]
    {
        model_chip_press(&mut u, key);
        assert_eq!(crate::a11y::focused_name(&u.ctx), expected, "{key:?} in model menu");
    }

    model_chip_press(&mut u, Key::ArrowRight);
    let sub = assert_submenu_state(&mut u, "anthropic/claude-sonnet-5.6", true, "open sonnet submenu");
    assert!(!sub.iter().any(|n| n.label() == Some("None")), "sonnet 5.6 submenu must omit None");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Auto", "ArrowRight should immediately focus Auto");
    for (key, expected) in
        [(Key::ArrowDown, "Low"), (Key::ArrowDown, "Medium"), (Key::ArrowDown, "High"), (Key::ArrowUp, "Medium"), (Key::ArrowUp, "Low")]
    {
        model_chip_press(&mut u, key);
        assert_eq!(crate::a11y::focused_name(&u.ctx), expected, "{key:?} in effort submenu");
    }

    model_chip_press(&mut u, Key::Enter);
    assert_chip_closed_and_focused(&mut u, chip_id, "after selecting Low");
    let active = u.app.chat.agents.active().map(|p| (p.model.clone(), p.reasoning));
    assert_eq!(active, Some(("anthropic/claude-sonnet-5.6".to_string(), Reasoning::Low)));
    assert_chip_label(&mut u, "anthropic/claude-sonnet-5.6", Some("Low"), "after selecting Low");
}

fn wait_until(u: &mut crate::layers_drag_tests::Ui, mut done: impl FnMut(&crate::FigApp) -> bool, label: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done(&u.app) {
        assert!(std::time::Instant::now() < deadline, "timed out waiting for {label}");
        std::thread::sleep(Duration::from_millis(10));
        u.frame(vec![]);
    }
}

#[test]
fn refreshed_catalog_updates_active_worker_effort_capabilities() {
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};
    use serde_json::Value;

    let models = json!({"data": [{
        "id": "openai/gpt-5.5",
        "supported_parameters": ["reasoning", "reasoning_effort"],
        "reasoning": {"mandatory": false, "supported_efforts": ["max", "high", "low", "none"]}
    }]});
    let server = stand_in(models);
    assert!(server.is_some(), "stand-in endpoint failed to bind");
    let Some((base, received)) = server else { return };

    let mut provider = Provider::new("OpenRouter", ApiKind::OpenAiCompletions, &base);
    provider.model = "openai/gpt-5.5".into();
    provider.models = vec!["openai/gpt-5.5".into()];
    provider.api_key = "k".into();
    provider.reasoning = Reasoning::Medium;
    let mut u = model_chip_ui(provider);

    crate::chat::send_in_place(&mut u.app, &u.ctx, "First turn".into());
    let first_raw = received.recv_timeout(Duration::from_secs(10));
    let Ok(first_raw) = first_raw else {
        assert_eq!(first_raw, Ok(String::new()), "turn 1 request body");
        return;
    };
    let first_body: Value = serde_json::from_str(&first_raw).unwrap_or(Value::Null);
    assert_eq!(first_body.get("reasoning_effort").and_then(Value::as_str), Some("medium"));
    wait_until(&mut u, |app| !app.chat.running, "turn 1 completion");

    u.app.chat.fetch_models(&u.ctx);
    wait_until(&mut u, |app| app.chat.agents.active().is_some_and(|p| p.model_efforts.contains_key("openai/gpt-5.5")), "catalog refresh");
    let label = model_chip_node(&mut u).and_then(|c| c.label().map(str::to_string)).unwrap_or_default();
    assert!(label.contains("openai/gpt-5.5") && !label.contains("Medium"), "chip should drop unsupported Medium: {label:?}");

    crate::chat::send_in_place(&mut u.app, &u.ctx, "Second turn".into());
    let second_raw = received.recv_timeout(Duration::from_secs(10));
    let Ok(second_raw) = second_raw else {
        assert_eq!(second_raw, Ok(String::new()), "turn 2 request body");
        return;
    };
    let second_body: Value = serde_json::from_str(&second_raw).unwrap_or(Value::Null);
    assert!(second_body.get("reasoning_effort").is_none(), "refreshed catalog must omit unsupported medium: {second_body}");
    wait_until(&mut u, |app| !app.chat.running, "turn 2 completion");
}

#[test]
fn direct_openai_gpt6_sol_and_luna_only_offer_tool_usable_efforts() {
    use egui::Key;
    use figcraft_agent::config::{PRESETS, Provider, Reasoning};
    use figcraft_agent::neutral::Message;

    let preset = PRESETS.iter().find(|p| p.name == "OpenAI");
    assert!(preset.is_some(), "OpenAI preset missing");
    let Some(preset) = preset else { return };
    let mut openai = Provider::from_preset(preset);
    openai.models = vec!["gpt-5.2".into(), "gpt-5.4".into(), "gpt-5.5".into(), "gpt-6-sol".into(), "gpt-6-luna".into()];
    openai.model = "gpt-5.4".into();
    openai.reasoning = Reasoning::High;
    let mut u = model_chip_ui(openai);

    let label = model_chip_node(&mut u).and_then(|c| c.label().map(str::to_string)).unwrap_or_default();
    assert!(label.contains("gpt-5.4") && !label.contains("High"), "direct OpenAI chip should drop stale High: {label:?}");

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open direct OpenAI menu");
    model_chip_press(&mut u, Key::ArrowUp);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5.2");
    model_chip_press(&mut u, Key::ArrowRight);
    let full_sub = assert_submenu_state(&mut u, "gpt-5.2", true, "gpt-5.2 full submenu");
    for allowed in ["Auto", "None", "Low", "Medium", "High"] {
        assert!(full_sub.iter().any(|n| n.label() == Some(allowed)), "gpt-5.2 must offer {allowed}");
    }
    model_chip_press(&mut u, Key::Escape);
    assert_submenu_state(&mut u, "gpt-5.2", false, "Escape from gpt-5.2 submenu");

    for model in ["gpt-5.4", "gpt-5.5", "gpt-6-sol", "gpt-6-luna"] {
        assert!(model_chip_step_to(&mut u, model), "ArrowDown should reach {model}");
        model_chip_press(&mut u, Key::ArrowRight);
        let sub = assert_submenu_state(&mut u, model, true, model);
        assert!(sub.iter().any(|n| n.label() == Some("Auto")) && sub.iter().any(|n| n.label() == Some("None")), "{model} must offer Auto and None");
        for banned in ["Low", "Medium", "High"] {
            assert!(!sub.iter().any(|n| n.label() == Some(banned)), "{model} must omit {banned} on direct OpenAI");
        }
        if model != "gpt-6-luna" {
            model_chip_press(&mut u, Key::Escape);
            assert_submenu_state(&mut u, model, false, "Escape from none-only submenu");
        }
    }

    assert!(model_chip_step_to(&mut u, "None"), "ArrowDown should reach None");
    model_chip_press(&mut u, Key::Enter);
    let active = u.app.chat.agents.active().cloned();
    assert_eq!(active.as_ref().map(|p| (p.model.as_str(), p.reasoning)), Some(("gpt-6-luna", Reasoning::Off)));
    let Some(active) = active else { return };
    let tool = json!({"name": "run_command", "description": "d", "inputSchema": {"type": "object"}});
    let body = figcraft_agent::openai::payload(&active, "s", &[Message::user_text("hi")], &[tool]);
    assert_eq!(body.get("reasoning_effort").and_then(serde_json::Value::as_str), Some("none"));
}

#[test]
fn direct_openai_responses_only_models_stay_direct_rows_without_submenus() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role};
    use figcraft_agent::config::{PRESETS, Provider, Reasoning};
    use figcraft_agent::neutral::Message;

    let preset = PRESETS.iter().find(|p| p.name == "OpenAI");
    assert!(preset.is_some(), "OpenAI preset missing");
    let Some(preset) = preset else { return };
    let models = ["gpt-6.1-terra", "gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.3-astra", "gpt-5.4-pro", "gpt-5.3-codex", "o3-pro"];
    let mut openai = Provider::from_preset(preset);
    openai.models = models.iter().map(|s| (*s).to_string()).collect();
    openai.model = "gpt-6.1-terra".into();
    openai.reasoning = Reasoning::High;
    let mut u = model_chip_ui(openai);

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open direct OpenAI Responses-only menu");
    let nodes = model_chip_nodes(&mut u);
    for model in models {
        let row = find_menu_item(&nodes, model);
        assert_eq!(row.map(egui::accesskit::Node::role), Some(Role::MenuItemCheckBox), "{model} must be a direct checkable item");
        assert_ne!(row.and_then(egui::accesskit::Node::has_popup), Some(HasPopup::Menu), "{model} must not expose a submenu");
    }
    assert!(model_chip_step_to(&mut u, "gpt-6.2-sol"), "ArrowDown should reach gpt-6.2-sol");
    model_chip_press(&mut u, Key::Enter);
    let active = u.app.chat.agents.active().cloned();
    assert_eq!(active.as_ref().map(|p| p.model.as_str()), Some("gpt-6.2-sol"));
    let Some(active) = active else { return };
    let tool = json!({"name": "run_command", "description": "d", "inputSchema": {"type": "object"}});
    let body = figcraft_agent::openai::payload(&active, "s", &[Message::user_text("hi")], &[tool]);
    assert!(body.get("reasoning_effort").is_none(), "Responses-only model must omit reasoning_effort: {body}");
}

#[test]
fn direct_deepseek_models_only_offer_tool_safe_efforts() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role};
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut deepseek = Provider::new("DeepSeek", ApiKind::OpenAiCompletions, "https://api.deepseek.com/v1");
    deepseek.models = vec!["deepseek-flash".into(), "deepseek-v4-pro".into(), "deepseek-reasoner".into(), "deepseek-chat".into()];
    deepseek.model = "deepseek-flash".into();
    deepseek.reasoning = Reasoning::High;
    let mut u = model_chip_ui(deepseek);

    let initial_label = model_chip_node(&mut u).and_then(|c| c.label().map(str::to_string)).unwrap_or_default();
    assert!(initial_label.contains("deepseek-flash") && !initial_label.contains("High"), "chip should drop stale High: {initial_label:?}");

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open direct DeepSeek menu");
    let open_nodes = model_chip_nodes(&mut u);
    for model in ["deepseek-reasoner", "deepseek-chat"] {
        let row = find_menu_item(&open_nodes, model);
        assert_eq!(row.map(egui::accesskit::Node::role), Some(Role::MenuItemCheckBox), "{model} must be a direct checkable item");
        assert_ne!(row.and_then(egui::accesskit::Node::has_popup), Some(HasPopup::Menu), "{model} must not expose a submenu");
    }

    for model in ["deepseek-flash", "deepseek-v4-pro"] {
        assert!(model_chip_step_to(&mut u, model), "ArrowDown should reach {model}");
        model_chip_press(&mut u, Key::ArrowRight);
        let sub = assert_submenu_state(&mut u, model, true, model);
        assert!(sub.iter().any(|n| n.label() == Some("Auto")) && sub.iter().any(|n| n.label() == Some("None")), "{model} must offer Auto and None");
        for banned in ["Low", "Medium", "High"] {
            assert!(!sub.iter().any(|n| n.label() == Some(banned)), "{model} must omit {banned} on direct DeepSeek");
        }
        model_chip_press(&mut u, Key::Escape);
        assert_submenu_state(&mut u, model, false, "Escape from direct DeepSeek submenu");
    }

    model_chip_press(&mut u, Key::ArrowUp);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "deepseek-flash", "ArrowUp should return to deepseek-flash");
    model_chip_press(&mut u, Key::ArrowRight);
    assert!(model_chip_step_to(&mut u, "None"), "ArrowDown should reach None");
    model_chip_press(&mut u, Key::Enter);
    let active = u.app.chat.agents.active().map(|p| (p.model.clone(), p.reasoning));
    assert_eq!(active, Some(("deepseek-flash".to_string(), Reasoning::Off)));
    assert_chip_label(&mut u, "deepseek-flash", Some("None"), "after selecting None on direct DeepSeek");
}

#[test]
fn anthropic_model_chip_omits_effort_and_submenus() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role, Toggled};
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut anthropic = Provider::new("Anthropic", ApiKind::AnthropicMessages, "https://example.test/v1");
    anthropic.models = vec!["claude-sonnet-4-5".into(), "claude-haiku-4-5".into()];
    anthropic.model = "claude-sonnet-4-5".into();
    anthropic.reasoning = Reasoning::High;
    let mut u = model_chip_ui(anthropic);

    let c = model_chip_node(&mut u).expect("Anthropic model chip button");
    assert_eq!(c.is_expanded(), Some(false), "closed Anthropic model chip should report collapsed");
    let chip_id = model_chip_widget_id(&u, &c).expect("Anthropic chip id");
    let label = c.label().unwrap_or_default().to_string();
    assert!(label.contains("claude-sonnet-4-5") && !label.contains("High"), "Anthropic chip should omit effort suffix: {label:?}");
    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open for Anthropic");
    assert_eq!(model_chip_node(&mut u).and_then(|n| n.is_expanded()), Some(true), "open Anthropic model chip should report expanded");
    let nodes = model_chip_nodes(&mut u);
    let active_row = find_menu_item(&nodes, "claude-sonnet-4-5").expect("active model row");
    assert_eq!((active_row.role(), active_row.toggled()), (Role::MenuItemCheckBox, Some(Toggled::True)));
    assert_eq!(active_row.is_expanded(), None, "direct active Anthropic row must not report expanded state");
    assert_ne!(active_row.has_popup(), Some(HasPopup::Menu), "active Anthropic model should not open a submenu");
    let other_row = find_menu_item(&nodes, "claude-haiku-4-5").expect("inactive model row");
    assert_eq!((other_row.role(), other_row.toggled()), (Role::MenuItemCheckBox, Some(Toggled::False)));
    assert_eq!(other_row.is_expanded(), None, "direct inactive Anthropic row must not report expanded state");
    assert_ne!(other_row.has_popup(), Some(HasPopup::Menu), "inactive Anthropic model should not open a submenu");

    assert!(model_chip_step_to(&mut u, "claude-haiku-4-5"), "ArrowDown should reach claude-haiku-4-5");
    model_chip_press(&mut u, Key::Enter);
    assert!(!egui::Popup::is_any_open(&u.ctx), "selecting an Anthropic model directly should close the menu");
    assert_eq!(model_chip_node(&mut u).and_then(|n| n.is_expanded()), Some(false), "chip should report collapsed after selecting Anthropic model");
    let chip_focus = crate::a11y::focused_name(&u.ctx);
    assert!(chip_focus.starts_with("Model:"), "selecting an Anthropic model must return focus to the model chip (got {chip_focus:?})");
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(chip_id), "selecting an Anthropic model must return egui focus to the chip widget");
    assert_eq!(u.app.chat.agents.active().expect("active provider").model, "claude-haiku-4-5");
}

fn collect_visible_text_in(shape: &egui::Shape, visible: egui::Rect, out: &mut String) {
    if !visible.is_positive() {
        return;
    }
    match shape {
        egui::Shape::Text(t) if t.visual_bounding_rect().intersects(visible) => {
            for placed in &t.galley.rows {
                let row_origin = t.pos + placed.pos.to_vec2();
                let row_rect = placed.rect().translate(t.pos.to_vec2());
                for g in &placed.row.glyphs {
                    let gx0 = row_origin.x + g.pos.x;
                    let gx1 = gx0 + g.advance_width;
                    let glyph_rect = egui::Rect::from_min_max(egui::pos2(gx0, row_rect.min.y), egui::pos2(gx1, row_rect.max.y));
                    if visible.contains_rect(glyph_rect) {
                        out.push(g.chr);
                    }
                }
            }
        }
        egui::Shape::Vec(v) => {
            for s in v {
                collect_visible_text_in(s, visible, out);
            }
        }
        _ => {}
    }
}

fn visible_model_chip_text(u: &mut crate::layers_drag_tests::Ui) -> Result<String, &'static str> {
    let chip = model_chip_node(u).ok_or("model chip button missing")?;
    let b = chip.bounds().ok_or("model chip bounds missing")?;
    let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
    let out = u.frame_output(vec![]);
    let mut text = String::new();
    for clipped in &out.shapes {
        collect_visible_text_in(&clipped.shape, rect.intersect(clipped.clip_rect), &mut text);
    }
    Ok(text)
}

#[test]
fn long_model_name_keeps_effort_suffix_visible_on_chip() {
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let long_id = "very-long-provider-namespace/gpt-5.5-extremely-long-reasoning-model-identifier-2026-preview";
    let mut openai = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
    openai.models = vec![long_id.into()];
    openai.model = long_id.into();
    openai.reasoning = Reasoning::Auto;
    let mut u = model_chip_ui(openai);

    let auto_visible = visible_model_chip_text(&mut u).expect("Auto chip visible text");
    assert!(auto_visible.contains('…') && auto_visible.ends_with(" ▾"), "long Auto chip should elide model name: {auto_visible:?}");
    assert!(!auto_visible.contains("High"), "Auto chip should not show High: {auto_visible:?}");

    u.app.chat.agents.active_mut().expect("active provider").reasoning = Reasoning::High;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let high_visible = visible_model_chip_text(&mut u).expect("High chip visible text");
    assert!(high_visible.contains('…'), "long High chip should still elide the model name: {high_visible:?}");
    assert!(
        high_visible.contains(" · High") && high_visible.ends_with(" ▾"),
        "long High chip must keep the effort suffix and chevron visible: {high_visible:?}"
    );
    assert_ne!(auto_visible, high_visible, "Auto and High chips must look distinct when elided");
}

#[test]
fn active_model_missing_from_list_still_exposes_row_and_effort_submenu() {
    use egui::Key;
    use egui::accesskit::{HasPopup, Role};
    use figcraft_agent::config::{ApiKind, Provider, Reasoning, SUBSCRIPTIONS};

    let mut openai = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
    openai.models = vec![String::new(), "gpt-5.5".into()];
    openai.model = "o3-custom".into();
    openai.reasoning = Reasoning::Low;
    let mut u = model_chip_ui(openai);

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open menu for custom active model");
    let nodes = model_chip_nodes(&mut u);
    let custom_row = find_menu_item(&nodes, "o3-custom").expect("active model absent from list should have a menu row");
    assert_eq!((custom_row.role(), custom_row.has_popup()), (Role::MenuItem, Some(HasPopup::Menu)));
    let desc = custom_row.description().unwrap_or_default();
    assert!(desc.contains("Low") && desc.contains("In use"), "custom row should show effort and active state: {desc:?}");
    assert!(
        !nodes.iter().any(|n| matches!(n.role(), Role::MenuItem | Role::MenuItemCheckBox) && n.label().unwrap_or_default().trim().is_empty()),
        "blank model ids must not render empty menu rows"
    );

    assert!(model_chip_step_to(&mut u, "o3-custom"), "ArrowDown should reach custom active model");
    model_chip_press(&mut u, Key::ArrowRight);
    assert!(model_chip_step_to(&mut u, "High"), "submenu for custom model should offer High");
    model_chip_press(&mut u, Key::Enter);
    let active = u.app.chat.agents.active().expect("active provider");
    assert_eq!((active.model.as_str(), active.reasoning), ("o3-custom", Reasoning::High));

    // CLI provider with empty active model keeps a single Default model row and no blank row.
    let codex = Provider::from_cli(&SUBSCRIPTIONS[1]);
    let mut cli_ui = model_chip_ui(codex);
    assert_eq!(open_model_chip_menu(&mut cli_ui), Ok(()), "open menu for CLI default model");
    let cli_nodes = model_chip_nodes(&mut cli_ui);
    let default_rows = cli_nodes
        .iter()
        .filter(|n| matches!(n.role(), Role::MenuItem | Role::MenuItemCheckBox) && n.label().is_some_and(|l| l.contains("Default model")))
        .count();
    assert_eq!(default_rows, 1, "CLI menu should show Default model exactly once");
    assert!(
        !cli_nodes.iter().any(|n| matches!(n.role(), Role::MenuItem | Role::MenuItemCheckBox) && n.label().unwrap_or_default().trim().is_empty()),
        "CLI empty model must not add a blank menu row"
    );
}

#[test]
fn escape_on_hovered_effort_submenu_stays_closed_until_explicit_open_or_leave() {
    use egui::Key;
    use figcraft_agent::config::{ApiKind, Provider, Reasoning};

    let mut openai = Provider::new("OpenAI", ApiKind::OpenAiCompletions, "https://example.test/v1");
    openai.models = vec!["gpt-5.5".into(), "gpt-5-mini".into()];
    openai.model = "gpt-5.5".into();
    openai.reasoning = Reasoning::Medium;
    let mut u = model_chip_ui(openai);

    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "open model menu");
    let open_nodes = model_chip_nodes(&mut u);
    let mini_row = find_menu_item(&open_nodes, "gpt-5-mini").expect("gpt-5-mini row");
    let mini_pos = crate::plugins_browse_tests::centre(mini_row);

    // Hover the parent model row so its submenu opens via pointer hover.
    move_pointer_to(&mut u, mini_pos);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "hovering model row");

    // Press Escape while the pointer remains stationary over the parent model row.
    model_chip_press(&mut u, Key::Escape);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert!(egui::Popup::is_any_open(&u.ctx), "first Escape should keep the parent model menu open");
    assert_submenu_state(&mut u, "gpt-5-mini", false, "after Escape with pointer hovering");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5-mini", "Escape should return focus to the hovered parent row");

    // Explicit keyboard activation still reopens the submenu even while pointer stays on the row.
    model_chip_press(&mut u, Key::ArrowRight);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "after ArrowRight with pointer hovering");

    // ArrowLeft also closes the submenu and suppresses hover reopening while the pointer stays on the row.
    model_chip_press(&mut u, Key::ArrowLeft);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert!(egui::Popup::is_any_open(&u.ctx), "ArrowLeft should keep the parent model menu open");
    assert_submenu_state(&mut u, "gpt-5-mini", false, "after ArrowLeft with pointer hovering");
    assert_eq!(crate::a11y::focused_name(&u.ctx), "gpt-5-mini", "ArrowLeft should return focus to the hovered parent row");

    // Reopen again, Escape closes only the submenu, and a second Escape closes the parent menu and restores chip focus.
    model_chip_press(&mut u, Key::ArrowRight);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "reopened via ArrowRight");
    model_chip_press(&mut u, Key::Escape);
    assert!(egui::Popup::is_any_open(&u.ctx), "Escape should close only the reopened submenu");
    assert_submenu_state(&mut u, "gpt-5-mini", false, "after Escape on reopened submenu");
    model_chip_press(&mut u, Key::Escape);
    assert!(!egui::Popup::is_any_open(&u.ctx), "second Escape must close the parent menu even with pointer over the row");
    assert!(crate::a11y::focused_name(&u.ctx).starts_with("Model:"), "second Escape must restore focus to the model chip");

    // Reopen menu, close via Escape on hover, then leave and re-enter the row to verify hover resumes.
    assert_eq!(open_model_chip_menu(&mut u), Ok(()), "reopen model menu");
    move_pointer_to(&mut u, mini_pos);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "hover in fresh menu");
    model_chip_press(&mut u, Key::Escape);
    assert_submenu_state(&mut u, "gpt-5-mini", false, "Escape in fresh menu");
    u.frame(vec![egui::Event::PointerMoved(egui::pos2(0.0, 0.0))]);
    u.frame(vec![]);
    move_pointer_to(&mut u, mini_pos);
    assert_submenu_state(&mut u, "gpt-5-mini", true, "leaving and re-entering row");
}

#[test]
fn tool_entries_store_structured_metadata_and_raw() {
    use figcraft_agent::{StepSummary, StepTitle};

    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolStart { id: "t1".into(), name: "create_node".into(), args: json!({"type": "frame", "name": "Card"}) });
    // Real `create_node` response shape: `{"id": N, "node": {...}}`.
    let payload = r#"{"id":12,"node":{"id":12,"name":"Card","absoluteBounds":{"width":320,"height":180}}}"#;
    chat.apply(ChatEvent::ToolEnd {
        id: "t1".into(),
        name: "create_node".into(),
        ok: true,
        title: "create_node".into(),
        text: payload.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { title, step_title, label, summary, step_summary, raw, state, .. } => {
            assert_eq!(title, "create_node");
            assert_eq!(step_title.as_ref(), Some(&StepTitle::CreatedLayerNamed { kind: "frame".into(), name: "Card".into() }));
            assert!(label.is_empty(), "new entries retain structured step_title instead of a frozen label string");
            assert_eq!(summary, "\"Card\" (320×180)");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::Layer { name: "Card".into(), dims: Some((320, 180)), children: 0 }));
            assert_eq!(raw, &format!("create_node\n{payload}"));
            assert_eq!(*state, ToolState::Ok);
        }
        _ => panic!("expected a tool entry"),
    }

    // Skill titles arriving on ToolEnd preserve canonical `load_skill` in `title` and `raw`
    // while keeping structured translatable `step_title`.
    chat.apply(ChatEvent::ToolStart { id: "t2".into(), name: "load_skill".into(), args: json!({"name": "Design review"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t2".into(),
        name: "load_skill".into(),
        ok: true,
        title: "Skill: Design review".into(),
        text: "loaded".into(),
        summary: None,
    });
    match &chat.entries[1] {
        Entry::Tool { title, step_title, label, raw, .. } => {
            assert_eq!(title, "load_skill", "canonical tool ID stays in Entry::Tool.title");
            assert_eq!(step_title.as_ref(), Some(&StepTitle::LoadedSkillNamed("Design review".into())));
            assert!(label.is_empty());
            assert!(raw.starts_with("load_skill\n"), "raw Details leads with canonical tool ID: {raw:?}");
        }
        _ => panic!("expected a tool entry"),
    }

    // Design system steps preserve canonical `design_system` while enriching `step_title`.
    chat.apply(ChatEvent::ToolStart { id: "t2b".into(), name: "design_system".into(), args: json!({}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t2b".into(),
        name: "design_system".into(),
        ok: true,
        title: "Design system: make the 00 · Design System page".into(),
        text: "done".into(),
        summary: None,
    });
    match &chat.entries[2] {
        Entry::Tool { title, step_title, label, raw, .. } => {
            assert_eq!(title, "design_system", "canonical tool ID stays in Entry::Tool.title");
            assert_eq!(step_title.as_ref(), Some(&StepTitle::DesignSystemCreate));
            assert!(label.is_empty());
            assert!(raw.starts_with("design_system\n"), "raw Details leads with canonical tool ID: {raw:?}");
        }
        _ => panic!("expected a tool entry"),
    }

    // Denying a `run_command` call preserves the canonical command ID (`file.export`) instead of
    // overwriting it with the `run_command` wrapper name.
    chat.apply(ChatEvent::ToolStart { id: "t2c".into(), name: "run_command".into(), args: json!({"command": "file.export"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t2c".into(),
        name: "run_command".into(),
        ok: false,
        title: "run_command".into(),
        text: "Denied by the user".into(),
        summary: None,
    });
    match &chat.entries[3] {
        Entry::Tool { title, raw, state, .. } => {
            assert_eq!(title, "file.export");
            assert_eq!(raw, "file.export\nDenied by the user");
            assert_eq!(*state, ToolState::Failed);
        }
        _ => panic!("expected a tool entry"),
    }

    // Complete raw Details payload (command header + response) is strictly capped at 8 KiB.
    let long_cmd = format!("custom.{}", "a".repeat(300));
    let long_body = "x".repeat(10_000);
    chat.apply(ChatEvent::ToolStart { id: "t2d".into(), name: "run_command".into(), args: json!({"command": long_cmd}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t2d".into(),
        name: "run_command".into(),
        ok: true,
        title: long_cmd.clone(),
        text: long_body,
        summary: None,
    });
    match &chat.entries[4] {
        Entry::Tool { raw, .. } => {
            assert!(raw.len() <= 8_192, "complete raw Details payload must stay within 8 KiB (got {})", raw.len());
            assert!(raw.starts_with(&long_cmd));
            assert!(raw.contains("bytes left out"));
        }
        _ => panic!("expected a tool entry"),
    }
}

#[test]
fn tool_entries_adjust_outcomes_and_preserve_precomputed_summaries() {
    use figcraft_agent::{StepSummary, StepTitle};

    let mut chat = Chat::default();

    // No-op undo reports Undo + Nothing to undo rather than Undid change + Completed.
    chat.apply(ChatEvent::ToolStart { id: "t2e".into(), name: "undo".into(), args: json!({}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t2e".into(),
        name: "undo".into(),
        ok: true,
        title: "undo".into(),
        text: r#"{"undone":false}"#.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { title, step_title, summary, step_summary, .. } => {
            assert_eq!(title, "undo");
            assert_eq!(step_title.as_ref(), Some(&StepTitle::Undo));
            assert_eq!(summary, "Nothing to undo");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::NothingToUndo));
        }
        _ => panic!("expected a tool entry"),
    }

    // Batch with `onError: "continue"` where both steps fail uses a neutral label and reports failed commands.
    chat.apply(ChatEvent::ToolStart { id: "t3".into(), name: "batch".into(), args: json!({"onError": "continue", "commands": [{}, {}]}) });
    let batch_payload =
        r#"[{"step":0,"command":"node.set","ok":false,"error":"no such layer"},{"step":1,"command":"node.set","ok":false,"error":"no such layer"}]"#;
    chat.apply(ChatEvent::ToolEnd {
        id: "t3".into(),
        name: "batch".into(),
        ok: true,
        title: "batch".into(),
        text: batch_payload.into(),
        summary: None,
    });
    match &chat.entries[1] {
        Entry::Tool { title, step_title, summary, step_summary, .. } => {
            assert_eq!(title, "batch");
            assert_eq!(step_title.as_ref(), Some(&StepTitle::BatchCommands(2)));
            assert_eq!(summary, "2 commands failed");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::BatchOutcomes { succeeded: 0, failed: 2 }));
        }
        _ => panic!("expected a tool entry"),
    }

    // A precomputed structured summary survives clipping of the Details payload.
    chat.apply(ChatEvent::ToolStart { id: "t4".into(), name: "get_node".into(), args: json!({"id": 7}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t4".into(),
        name: "get_node".into(),
        ok: true,
        title: "get_node".into(),
        text: "{\"id\":7\n…[9000 bytes left out]…\n}".into(),
        summary: Some(StepSummary::Layer { name: "Hero".into(), dims: Some((1440, 810)), children: 12 }),
    });
    match &chat.entries[2] {
        Entry::Tool { step_title, summary, step_summary, raw, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::InspectedLayerById(7)));
            assert_eq!(summary, "\"Hero\" (1440×810, 12 children)");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::Layer { name: "Hero".into(), dims: Some((1440, 810)), children: 12 }));
            assert!(raw.contains("bytes left out"), "Details keeps clipped raw payload");
        }
        _ => panic!("expected a tool entry"),
    }
}

#[test]
fn tool_entries_roundtrip_structured_metadata_and_load_older_chats() {
    use figcraft_agent::{StepSummary, StepTitle};

    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolStart { id: "t1".into(), name: "create_node".into(), args: json!({"type": "frame", "name": "Card"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "t1".into(),
        name: "create_node".into(),
        ok: true,
        title: "create_node".into(),
        text: r#"{"id":12,"node":{"id":12,"name":"Card","absoluteBounds":{"width":320,"height":180}}}"#.into(),
        summary: None,
    });

    // Persisting and reloading via `save_entries` / `load_entries` retains structured metadata.
    let dir = std::env::temp_dir().join(format!("figcraft-chat-steps-roundtrip-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    chat.chats_dir = Some(dir.clone());
    chat.doc_key = Some("steps-doc".into());
    chat.save_entries();
    let reloaded = chat.load_entries();
    assert_eq!(reloaded.len(), 1);
    match &reloaded[0] {
        Entry::Tool { step_title, step_summary, label, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::CreatedLayerNamed { kind: "frame".into(), name: "Card".into() }));
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::Layer { name: "Card".into(), dims: Some((320, 180)), children: 0 }));
            assert!(label.is_empty());
        }
        _ => panic!("expected reloaded tool entry"),
    }
    let _ = std::fs::remove_dir_all(&dir);

    // Older saved chats without `step_title`, `label`, `step_summary`, or `raw` deserialize cleanly.
    let legacy = r#"[{"Tool":{"title":"comment.list","summary":"{\"comments\":[{\"id\":1}]}","state":"Ok"}}]"#;
    let decoded: Vec<Entry> = serde_json::from_str(legacy).expect("legacy tool entry loads");
    match &decoded[0] {
        Entry::Tool { title, step_title, label, summary, step_summary, raw, layers, .. } => {
            assert_eq!(title, "comment.list");
            assert!(step_title.is_none());
            assert!(label.is_empty());
            assert_eq!(summary, r#"{"comments":[{"id":1}]}"#);
            assert!(step_summary.is_none());
            assert!(raw.is_empty());
            assert!(layers.is_empty());
        }
        _ => panic!("expected a tool entry"),
    }
    let reencoded = serde_json::to_string(&decoded).expect("serializes");
    assert!(
        !reencoded.contains("\"step_title\"")
            && !reencoded.contains("\"label\"")
            && !reencoded.contains("\"step_summary\"")
            && !reencoded.contains("\"raw\""),
        "{reencoded}"
    );
}

#[test]
fn tool_step_disclosure_shows_human_title_and_toggles_raw_details_via_click_and_enter() {
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, accesskit::Role, vec2};

    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    let run_panel = |app: &mut crate::FigApp, events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::chat::panel(app, ui));
        out.textures_delta.clear();
        out.platform_output.accesskit_update.expect("AccessKit update")
    };
    let find_button = |update: &egui::accesskit::TreeUpdate, label: &str| {
        update.nodes.iter().find_map(|(id, n)| {
            (n.role() == Role::Button && n.label() == Some(label)).then(|| {
                let b = n.bounds().expect("button bounds");
                (*id, Pos2::new(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32), n.is_expanded(), n.description().map(str::to_string))
            })
        })
    };
    let click = |app: &mut crate::FigApp, at: Pos2| {
        for pressed in [true, false] {
            let _ = run_panel(
                app,
                vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }],
            );
        }
        run_panel(app, vec![])
    };
    let press_key = |app: &mut crate::FigApp, key: Key| {
        let mut last = None;
        for pressed in [true, false] {
            last = Some(run_panel(app, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]));
        }
        last.expect("key update")
    };
    fn node_text(n: &egui::accesskit::Node) -> Option<&str> {
        n.label().or_else(|| n.value())
    }
    let dump = |update: &egui::accesskit::TreeUpdate| -> Vec<String> {
        update.nodes.iter().filter_map(|(_, n)| node_text(n).map(|s| format!("{:?}:{s}", n.role()))).collect()
    };

    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.chat.ensure_loaded(None);
    // Let the panel sync to the document before adding entries so `sync_document` does not clear them.
    let _ = run_panel(&mut app, vec![]);
    let payload = r#"{"comments":[{"id":1},{"id":2}]}"#;
    app.chat.apply(ChatEvent::ToolStart { id: "t1".into(), name: "run_command".into(), args: json!({"command": "comment.list"}) });
    app.chat.apply(ChatEvent::ToolEnd {
        id: "t1".into(),
        name: "run_command".into(),
        ok: true,
        title: "comment.list".into(),
        text: payload.into(),
        summary: None,
    });

    // Open the collapsed "1 step" group.
    let update = run_panel(&mut app, vec![]);
    let (_, group_at, group_open, _) = find_button(&update, "1 step").unwrap_or_else(|| panic!("step group disclosure: {:?}", dump(&update)));
    assert_eq!(group_open, Some(false));
    let update = click(&mut app, group_at);

    assert!(update.nodes.iter().any(|(_, n)| node_text(n) == Some("Read comments")), "shows human step title: {:?}", dump(&update));
    assert!(update.nodes.iter().any(|(_, n)| node_text(n) == Some("2 comments")), "shows human step summary: {:?}", dump(&update));
    let (_, details_at, details_open, details_desc) =
        find_button(&update, "Details").unwrap_or_else(|| panic!("raw details disclosure: {:?}", dump(&update)));
    assert_eq!(details_open, Some(false));
    assert_eq!(details_desc.as_deref(), Some("Show raw tool details"));
    assert!(!update.nodes.iter().any(|(_, n)| node_text(n).is_some_and(|l| l.contains(payload))), "raw payload starts hidden");

    // Expand via click.
    let update = click(&mut app, details_at);
    let (_, hide_at, hide_open, hide_desc) =
        find_button(&update, "Details").unwrap_or_else(|| panic!("expanded raw details disclosure: {:?}", dump(&update)));
    assert_eq!(hide_open, Some(true));
    assert_eq!(hide_desc.as_deref(), Some("Hide raw tool details"));
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n).is_some_and(|l| l.contains(payload))),
        "raw payload is visible when expanded: {:?}",
        dump(&update)
    );

    // Collapse via click, then focus via Tab and expand via Enter.
    let mut update = click(&mut app, hide_at);
    let (details_id, _, details_open, details_desc) =
        find_button(&update, "Details").unwrap_or_else(|| panic!("collapsed raw details disclosure: {:?}", dump(&update)));
    assert_eq!(details_open, Some(false));
    assert_eq!(details_desc.as_deref(), Some("Show raw tool details"));
    let mut focused = update.focus == details_id;
    for _ in 0..20 {
        if focused {
            break;
        }
        update = press_key(&mut app, Key::Tab);
        focused = update.focus == details_id;
    }
    assert!(focused, "Tab reaches the raw details disclosure (focus={:?}, want={details_id:?}): {:?}", update.focus, dump(&update));
    let _ = press_key(&mut app, Key::Enter);
    let update = run_panel(&mut app, vec![]);
    let (_, _, expanded_open, expanded_desc) = find_button(&update, "Details").expect("expanded Details button");
    assert_eq!(expanded_open, Some(true));
    assert_eq!(expanded_desc.as_deref(), Some("Hide raw tool details"));
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n).is_some_and(|l| l.contains(payload))),
        "Enter toggles raw payload open: {:?}",
        dump(&update)
    );

    // Tab enters the read-only raw details text view, Shift+ArrowLeft selects text via keyboard
    // (caret starts at the end on focus), and Tab moves cleanly out with no focus trap.
    let raw_node_id = update
        .nodes
        .iter()
        .find_map(|(id, n)| {
            (n.role() == Role::MultilineTextInput && n.value().is_some_and(|v| v.contains(payload))).then_some((*id, n.is_read_only()))
        })
        .unwrap_or_else(|| panic!("read-only MultilineTextInput for raw details: {:?}", dump(&update)));
    assert!(raw_node_id.1, "raw details text view must be read-only");
    let update = press_key(&mut app, Key::Tab);
    assert_eq!(update.focus, raw_node_id.0, "Tab moves focus into the raw details text view");
    for pressed in [true, false] {
        let _ =
            run_panel(&mut app, vec![Event::Key { key: Key::ArrowLeft, physical_key: None, pressed, repeat: false, modifiers: Modifiers::SHIFT }]);
    }
    let update = run_panel(&mut app, vec![]);
    let raw_node = update.nodes.iter().find_map(|(id, n)| (*id == raw_node_id.0).then_some(n)).expect("focused raw details node");
    let sel = raw_node.text_selection().expect("keyboard Shift+ArrowLeft creates a text selection");
    assert_ne!(sel.anchor, sel.focus, "raw details text must be selectable with keyboard only");
    let after_tab = press_key(&mut app, Key::Tab);
    assert_ne!(after_tab.focus, raw_node_id.0, "Tab leaves raw details with no focus trap");

    // Switching conversations must not carry open disclosure state into another conversation's matching row.
    app.chat.switch_conversation("other-conversation".into());
    let other_payload = r#"{"comments":[{"id":99}]}"#;
    app.chat.apply(ChatEvent::ToolStart { id: "t2".into(), name: "run_command".into(), args: json!({"command": "comment.list"}) });
    app.chat.apply(ChatEvent::ToolEnd {
        id: "t2".into(),
        name: "run_command".into(),
        ok: true,
        title: "comment.list".into(),
        text: other_payload.into(),
        summary: None,
    });
    let update = run_panel(&mut app, vec![]);
    let (_, other_group_at, other_group_open, _) =
        find_button(&update, "1 step").unwrap_or_else(|| panic!("other conversation step group: {:?}", dump(&update)));
    assert_eq!(other_group_open, Some(false), "tool group starts collapsed in the new conversation");
    let update = click(&mut app, other_group_at);
    let (_, _, other_details_open, _) =
        find_button(&update, "Details").unwrap_or_else(|| panic!("other conversation details disclosure: {:?}", dump(&update)));
    assert_eq!(other_details_open, Some(false), "raw Details starts collapsed in the new conversation");
    assert!(
        !update.nodes.iter().any(|(_, n)| node_text(n).is_some_and(|l| l.contains(other_payload))),
        "raw payload does not auto-open across conversations"
    );
}

#[test]
fn tool_step_rendering_prefers_structured_metadata_over_stale_strings() {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, accesskit::Role, vec2};

    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    let run_panel = |app: &mut crate::FigApp, events: Vec<Event>| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::chat::panel(app, ui));
        out.textures_delta.clear();
        out.platform_output.accesskit_update.expect("AccessKit update")
    };
    let find_button = |update: &egui::accesskit::TreeUpdate, label: &str| {
        update.nodes.iter().find_map(|(_, n)| {
            (n.role() == Role::Button && n.label() == Some(label)).then(|| {
                let b = n.bounds().expect("button bounds");
                Pos2::new(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
            })
        })
    };
    let click = |app: &mut crate::FigApp, at: Pos2| {
        for pressed in [true, false] {
            let _ = run_panel(
                app,
                vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }],
            );
        }
        run_panel(app, vec![])
    };
    fn node_text(n: &egui::accesskit::Node) -> Option<&str> {
        n.label().or_else(|| n.value())
    }
    let dump = |update: &egui::accesskit::TreeUpdate| -> Vec<String> {
        update.nodes.iter().filter_map(|(_, n)| node_text(n).map(|s| format!("{:?}:{s}", n.role()))).collect()
    };

    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.chat.ensure_loaded(None);
    let _ = run_panel(&mut app, vec![]);

    // Rendering prefers structured `step_title`/`step_summary` over stale localized string fields
    // (e.g. a conversation captured while French was active, then viewed in English), while
    // preserving stored `label`/`summary` fallbacks for older chats and stored error messages.
    app.chat.switch_conversation("structured-and-legacy".into());
    app.chat.entries.push(Entry::Tool {
        title: "comment.list".into(),
        step_title: Some(figcraft_agent::StepTitle::ReadComments),
        label: "Lire les commentaires".into(),
        summary: "Terminé".into(),
        step_summary: Some(figcraft_agent::StepSummary::Completed),
        raw: String::new(),
        state: ToolState::Ok,
        layers: Vec::new(),
    });
    app.chat.entries.push(Entry::Tool {
        title: "create_node".into(),
        step_title: None,
        label: "Created frame \"Legacy\"".into(),
        summary: "\"Legacy\" (100×50)".into(),
        step_summary: None,
        raw: "create_node\n{}".into(),
        state: ToolState::Ok,
        layers: Vec::new(),
    });
    app.chat.entries.push(Entry::Tool {
        title: "create_node".into(),
        step_title: Some(figcraft_agent::StepTitle::CreatedLayerNamed { kind: "frame".into(), name: "Blocked".into() }),
        label: String::new(),
        summary: "permission denied".into(),
        step_summary: Some(figcraft_agent::StepSummary::Text("permission denied".into())),
        raw: "create_node\npermission denied".into(),
        state: ToolState::Failed,
        layers: Vec::new(),
    });
    let update = run_panel(&mut app, vec![]);
    let group_at = find_button(&update, "3 steps, 1 failed").unwrap_or_else(|| panic!("3 steps group: {:?}", dump(&update)));
    let update = click(&mut app, group_at);
    assert!(update.nodes.iter().any(|(_, n)| node_text(n) == Some("Read comments")), "translates structured step_title: {:?}", dump(&update));
    assert!(update.nodes.iter().any(|(_, n)| node_text(n) == Some("Completed")), "translates structured step_summary: {:?}", dump(&update));
    assert!(!update.nodes.iter().any(|(_, n)| node_text(n) == Some("Lire les commentaires")), "ignores stale label when step_title is present");
    assert!(!update.nodes.iter().any(|(_, n)| node_text(n) == Some("Terminé")), "ignores stale summary when step_summary is present");
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n) == Some("Created frame \"Legacy\"")),
        "falls back to stored label on older chats: {:?}",
        dump(&update)
    );
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n) == Some("\"Legacy\" (100×50)")),
        "falls back to stored summary on older chats: {:?}",
        dump(&update)
    );
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n) == Some("Create frame \"Blocked\"")),
        "failed create_node uses neutral non-completed title: {:?}",
        dump(&update)
    );
    assert!(
        !update.nodes.iter().any(|(_, n)| node_text(n) == Some("Created frame \"Blocked\"")),
        "failed create_node must not report a completed creation"
    );
    assert!(
        update.nodes.iter().any(|(_, n)| node_text(n) == Some("permission denied")),
        "preserves stored error message verbatim: {:?}",
        dump(&update)
    );
}

#[test]
fn running_status_reports_elapsed_seconds_after_two_seconds() {
    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.chat.ensure_loaded(None);
    app.chat.running = true;
    app.chat.turn_started = Some(Instant::now() - Duration::from_secs(5));
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| crate::chat::panel(&mut app, ui));
    out.textures_delta.clear();
    let update = out.platform_output.accesskit_update.expect("AccessKit update");
    let (_, node) = update.nodes.iter().find(|(_, n)| n.role() == egui::accesskit::Role::Status).expect("live status node");
    let status = node.label().expect("status label");
    assert_eq!(node.live(), Some(egui::accesskit::Live::Polite));
    assert!(status.starts_with("Working… · ") && status.ends_with(" s"), "elapsed status should use localized '{{n}} s' catalog format: {status}");
    assert_eq!(node.description(), Some("The agent is working on the canvas"));
}

fn find_text_color(shape: &egui::Shape, target: &str) -> Option<egui::Color32> {
    match shape {
        egui::Shape::Text(t) if t.galley.text() == target => Some(
            t.galley
                .job
                .sections
                .first()
                .map(|s| s.format.color)
                .filter(|&c| c != egui::Color32::PLACEHOLDER)
                .unwrap_or_else(|| t.override_text_color.unwrap_or(t.fallback_color)),
        ),
        egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find_text_color(s, target)),
        _ => None,
    }
}

#[test]
fn expanded_step_summaries_meet_text_contrast_in_light_and_dark_themes() {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, accesskit::Role, vec2};
    use figcraft_agent::{StepSummary, StepTitle};

    for tokens in [crate::theme::Tokens::light(), crate::theme::Tokens::dark()] {
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        crate::theme::apply(&ctx, tokens);
        let run = |app: &mut crate::FigApp, events: Vec<Event>| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| crate::chat::panel(app, ui));
            out.textures_delta.clear();
            out
        };

        let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.chat.ensure_loaded(None);
        let _ = run(&mut app, vec![]);
        app.chat.entries.push(Entry::Tool {
            title: "comment.list".into(),
            step_title: Some(StepTitle::ReadComments),
            label: String::new(),
            summary: "Ok summary sentinel".into(),
            step_summary: Some(StepSummary::Text("Ok summary sentinel".into())),
            raw: String::new(),
            state: ToolState::Ok,
            layers: Vec::new(),
        });
        app.chat.entries.push(Entry::Tool {
            title: "create_node".into(),
            step_title: Some(StepTitle::CreatedLayer { kind: "frame".into() }),
            label: String::new(),
            summary: "Failed summary sentinel".into(),
            step_summary: Some(StepSummary::Text("Failed summary sentinel".into())),
            raw: String::new(),
            state: ToolState::Failed,
            layers: Vec::new(),
        });

        let out = run(&mut app, vec![]);
        let update = out.platform_output.accesskit_update.expect("AccessKit update");
        let group_at = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == Role::Button && n.label() == Some("2 steps, 1 failed")).then(|| {
                    let b = n.bounds()?;
                    Some(Pos2::new(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
                })?
            })
            .expect("2 steps group button");
        for pressed in [true, false] {
            let _ = run(
                &mut app,
                vec![
                    Event::PointerMoved(group_at),
                    Event::PointerButton { pos: group_at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
                ],
            );
        }
        let expanded = run(&mut app, vec![]);
        for (text, want_color) in [("Ok summary sentinel", tokens.text_secondary), ("Failed summary sentinel", tokens.text)] {
            let ink = expanded.shapes.iter().find_map(|c| find_text_color(&c.shape, text)).expect("rendered summary text shape");
            assert_eq!(ink, want_color, "dark={} text={text:?}", tokens.dark);
            let ratio = crate::theme::ratio(ink, tokens.panel);
            assert!(ratio >= 4.5, "dark={} text={text:?} contrast={ratio:.2}:1 (< 4.5:1)", tokens.dark);
        }
    }
}

fn split_omitted_marker(body: &str) -> Option<(usize, usize)> {
    let prefix = "\n…[";
    let suffix = " bytes left out]…\n";
    let start = body.find(prefix)?;
    let num_start = start + prefix.len();
    let suffix_rel = body[num_start..].find(suffix)?;
    let omitted = body[num_start..num_start + suffix_rel].parse::<usize>().ok()?;
    let end = num_start + suffix_rel + suffix.len();
    Some((start + (body.len() - end), omitted))
}

#[test]
fn design_fix_distinguishes_previews_no_ops_failures_and_orphaned_ends() {
    use crate::chat::{format_step_summary, format_step_title, render_step_title};
    use figcraft_agent::{StepSummary, StepTitle};

    let cases = [
        (
            json!({"dryRun": true}),
            true,
            r#"{"dryRun":true,"changed":3}"#,
            StepTitle::PreviewedDesignFixes,
            "Previewed design fixes",
            StepSummary::DesignFixesPreview(3),
            "3 fixes previewed",
        ),
        (
            json!({"dryRun": true}),
            true,
            r#"{"dryRun":true,"changed":1}"#,
            StepTitle::PreviewedDesignFixes,
            "Previewed design fixes",
            StepSummary::DesignFixesPreview(1),
            "1 fix previewed",
        ),
        (
            json!({"dryRun": true}),
            true,
            r#"{"dryRun":true,"changed":0}"#,
            StepTitle::PreviewedDesignFixes,
            "Previewed design fixes",
            StepSummary::DesignFixesPreview(0),
            "No fixes to apply",
        ),
        (
            json!({"dryRun": false}),
            true,
            r#"{"dryRun":false,"changed":0}"#,
            StepTitle::DesignFixes,
            "Design fixes",
            StepSummary::DesignFixesApplied(0),
            "No fixes applied",
        ),
        (
            json!({"dryRun": false}),
            true,
            r#"{"dryRun":false,"changed":1}"#,
            StepTitle::AppliedDesignFixes,
            "Applied design fixes",
            StepSummary::DesignFixesApplied(1),
            "1 fix applied",
        ),
        (
            json!({"dryRun": false}),
            true,
            r#"{"dryRun":false,"changed":4}"#,
            StepTitle::AppliedDesignFixes,
            "Applied design fixes",
            StepSummary::DesignFixesApplied(4),
            "4 fixes applied",
        ),
    ];

    for (idx, (params, ok, payload, want_title, want_title_text, want_summary, want_summary_text)) in cases.into_iter().enumerate() {
        let mut chat = Chat::default();
        let id = format!("df-{idx}");
        chat.apply(ChatEvent::ToolStart { id: id.clone(), name: "run_command".into(), args: json!({"command": "design.fix", "params": params}) });
        chat.apply(ChatEvent::ToolEnd { id, name: "run_command".into(), ok, title: "design.fix".into(), text: payload.into(), summary: None });
        match &chat.entries[0] {
            Entry::Tool { step_title, step_summary, state, .. } => {
                assert_eq!(step_title.as_ref(), Some(&want_title), "{payload}");
                assert_eq!(format_step_title(&want_title, *state), want_title_text, "{payload}");
                assert_eq!(step_summary.as_ref(), Some(&want_summary), "{payload}");
                assert_eq!(format_step_summary(&want_summary), want_summary_text, "{payload}");
            }
            _ => panic!("expected a tool entry"),
        }
    }

    // Failed apply and preview calls use neutral non-completed titles.
    for (dry_run, want_title, want_text) in
        [(false, StepTitle::AppliedDesignFixes, "Apply design fixes"), (true, StepTitle::PreviewedDesignFixes, "Preview design fixes")]
    {
        let mut chat = Chat::default();
        chat.apply(ChatEvent::ToolStart {
            id: "df-fail".into(),
            name: "run_command".into(),
            args: json!({"command": "design.fix", "params": {"dryRun": dry_run}}),
        });
        chat.apply(ChatEvent::ToolEnd {
            id: "df-fail".into(),
            name: "run_command".into(),
            ok: false,
            title: "design.fix".into(),
            text: "design review failed".into(),
            summary: None,
        });
        match &chat.entries[0] {
            Entry::Tool { step_title, state, .. } => {
                assert_eq!(step_title.as_ref(), Some(&want_title));
                assert_eq!(*state, ToolState::Failed);
                assert_eq!(format_step_title(&want_title, *state), want_text);
            }
            _ => panic!("expected a tool entry"),
        }
    }

    // Orphaned ToolEnd (no ToolStart args) still detects preview mode from the JSON result.
    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolEnd {
        id: "orphan".into(),
        name: "run_command".into(),
        ok: true,
        title: "design.fix".into(),
        text: r#"{"dryRun":true,"changed":2}"#.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { step_title, step_summary, state, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::PreviewedDesignFixes));
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::DesignFixesPreview(2)));
            assert_eq!(format_step_title(step_title.as_ref().expect("step_title"), *state), "Previewed design fixes");
        }
        _ => panic!("expected a tool entry"),
    }

    // Legacy fallback without `step_title` or `label` applies `for_outcome` from JSON `summary`.
    assert_eq!(render_step_title("design.fix", None, "", None, r#"{"dryRun":true,"changed":2}"#, ToolState::Ok), "Previewed design fixes");
    assert_eq!(render_step_title("design.fix", None, "", None, r#"{"dryRun":false,"changed":0}"#, ToolState::Ok), "Design fixes");
    assert_eq!(render_step_title("design.fix", None, "", Some(&StepSummary::DesignFixesPreview(1)), "", ToolState::Ok), "Previewed design fixes");
    assert_eq!(render_step_title("design.fix", None, "", None, "done", ToolState::Ok), "Design fixes");
    assert_eq!(render_step_title("design.fix", None, "", None, "failed", ToolState::Failed), "Apply design fixes");
}

#[test]
fn design_fix_handles_cli_shortened_and_truncated_engine_responses() {
    use crate::chat::{format_step_summary, format_step_title, render_step_title};
    use figcraft_agent::{StepSummary, StepTitle};

    // Real zero-change `design.fix` response shortened to 160 chars + '…' (craft-agent / CLI shape).
    let mut s = figcraft_engine::Session::new();
    let page = s.page().expect("page");
    s.execute(
        "node.create",
        &json!({"type": "frame", "name": "Off grid", "x": 0.0, "y": 0.0, "width": 100.0, "height": 40.0, "props": {"layout": "vertical", "gap": 13}}),
    )
    .expect("off-grid frame");
    let zero = s.execute("design.fix", &json!({"scope": "page", "limit": 1_000, "rules": ["radius.off-scale"]})).expect("zero-change design.fix");
    let zero_json = serde_json::to_string(&zero).expect("json");
    assert!(zero_json.chars().count() > 160, "expected >160 chars: {zero_json}");
    let mut shortened: String = zero_json.chars().take(160).collect();
    shortened.push('…');

    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolStart {
        id: "cli-df".into(),
        name: "run_command".into(),
        args: json!({"command": "design.fix", "params": {"scope": "page", "rules": ["radius.off-scale"]}}),
    });
    chat.apply(ChatEvent::ToolEnd {
        id: "cli-df".into(),
        name: "run_command".into(),
        ok: true,
        title: "design.fix".into(),
        text: shortened.clone(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { step_title, step_summary, state, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::DesignFixes));
            assert_eq!(format_step_title(step_title.as_ref().expect("step_title"), *state), "Design fixes");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::Completed));
            assert_eq!(format_step_summary(step_summary.as_ref().expect("step_summary")), "Completed");
        }
        _ => panic!("expected a tool entry"),
    }

    let legacy_json = serde_json::to_string(&json!([{"Tool": {"title": "design.fix", "summary": shortened, "state": "Ok"}}])).expect("json");
    let decoded: Vec<Entry> = serde_json::from_str(&legacy_json).expect("legacy entry");
    match &decoded[0] {
        Entry::Tool { title, step_title, label, summary, step_summary, state, .. } => {
            assert_eq!(render_step_title(title, step_title.as_ref(), label, step_summary.as_ref(), summary, *state), "Design fixes");
        }
        _ => panic!("expected a tool entry"),
    }

    // Truncated real `design.fix` at node limit with both `dryRun: true` and `dryRun: false`.
    {
        let doc = s.doc_mut().expect("doc");
        for i in 0..1_002 {
            doc.create(page, figcraft_doc::NodeKind::Rectangle, &format!("Filler {i}"), 0.0, 0.0, 1.0, 1.0).expect("filler");
        }
    }
    for dry_run in [true, false] {
        let r = s
            .execute("design.fix", &json!({"scope": "page", "limit": 1_000, "rules": ["spacing.off-grid"], "dryRun": dry_run}))
            .expect("truncated design.fix");
        assert_eq!(r["truncated"], true, "{r}");
        assert_eq!(r["changed"], 0, "{r}");
        let raw_json = serde_json::to_string(&r).expect("json");
        assert_eq!(figcraft_agent::step_summary("design.fix", &raw_json, true), StepSummary::DesignFixesTruncated);

        let mut chat = Chat::default();
        let id = format!("trunc-{dry_run}");
        chat.apply(ChatEvent::ToolStart {
            id: id.clone(),
            name: "run_command".into(),
            args: json!({"command": "design.fix", "params": {"scope": "page", "limit": 1_000, "dryRun": dry_run}}),
        });
        chat.apply(ChatEvent::ToolEnd { id, name: "run_command".into(), ok: true, title: "design.fix".into(), text: raw_json, summary: None });
        match &chat.entries[0] {
            Entry::Tool { step_title, step_summary, state, .. } => {
                assert_eq!(step_summary.as_ref(), Some(&StepSummary::DesignFixesTruncated));
                assert_eq!(format_step_summary(step_summary.as_ref().expect("step_summary")), "Review incomplete (layer limit reached)");
                assert_eq!(step_title.as_ref(), Some(&StepTitle::DesignFixes));
                assert_eq!(format_step_title(step_title.as_ref().expect("step_title"), *state), "Design fixes");
            }
            _ => panic!("expected a tool entry"),
        }
    }
}

#[test]
fn raw_details_preserve_exact_omitted_byte_counts_after_clipping() {
    use figcraft_agent::{Agent, ApiKind, Provider, RAW_DETAILS_MAX_BYTES, clip_raw_details};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::atomic::AtomicBool;

    // 20,000-byte ASCII `get_node` payload pre-clipped to 8 KiB, then wrapped with its header.
    let original = "a".repeat(20_000);
    let pre_clipped = clip_raw_details(&original, RAW_DETAILS_MAX_BYTES);
    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolEnd { id: "g1".into(), name: "get_node".into(), ok: true, title: "get_node".into(), text: pre_clipped, summary: None });
    match &chat.entries[0] {
        Entry::Tool { raw, .. } => {
            assert!(raw.len() <= RAW_DETAILS_MAX_BYTES, "raw len={}", raw.len());
            let body = raw.strip_prefix("get_node\n").expect("header prefix");
            let (kept, omitted) = split_omitted_marker(body).expect("omission marker");
            assert_eq!(kept + omitted, 20_000);
        }
        _ => panic!("expected a tool entry"),
    }

    // End-to-end through `Agent::run_turn` (and `Agent::run_tool`) for 20,000-byte and
    // 100,000-byte (> TOOL_TEXT_MAX) payloads fed directly into `Chat::apply(ToolEnd)`.
    for total_len in [20_000usize, 100_000usize] {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            let mut turn = 0;
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req = String::new();
                let _ = reader.read_line(&mut req);
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':')
                        && k.eq_ignore_ascii_case("content-length")
                    {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; content_len];
                let _ = reader.read_exact(&mut body);
                let (ctype, reply) = if req.starts_with("GET") {
                    ("application/json", json!({"data": []}).to_string())
                } else {
                    turn += 1;
                    let chunk = if turn == 1 {
                        json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": "run_command", "arguments": "{\"command\":\"get_node\",\"params\":{\"id\":1}}"}}]}, "finish_reason": "tool_calls"}]})
                    } else {
                        json!({"choices": [{"delta": {"content": "Done."}, "finish_reason": "stop"}]})
                    };
                    ("text/event-stream", format!("data: {chunk}\n\ndata: [DONE]\n\n"))
                };
                let _ =
                    write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
                let _ = stream.flush();
            }
        });

        let payload_value = json!({"payload": "x".repeat(total_len - 14)});
        assert_eq!(serde_json::to_string(&payload_value).expect("json").len(), total_len);
        let (bridge, remote) = figcraft_agent::bridge::pair("Test", Arc::new(|| {}));
        let backend_thread = std::thread::spawn(move || {
            let call = bridge.calls.recv_timeout(Duration::from_secs(5)).expect("tool call");
            let _ = call.reply.send(Ok(payload_value));
        });

        let mut provider = Provider::new("Stand-in", ApiKind::OpenAiCompletions, &format!("http://{addr}/v1"));
        provider.model = "m".into();
        provider.api_key = "k".into();
        let mut agent = Agent::new(provider, remote);
        let events = std::sync::Mutex::new(Vec::<ChatEvent>::new());
        agent
            .run_turn(
                "inspect",
                None,
                &|event| {
                    if let Ok(mut list) = events.lock() {
                        list.push(event);
                    }
                },
                &Arc::new(AtomicBool::new(false)),
            )
            .expect("turn succeeds");
        backend_thread.join().expect("backend thread");

        let mut chat = Chat::default();
        for event in events.into_inner().expect("events") {
            chat.apply(event);
        }
        let raw = chat
            .entries
            .iter()
            .find_map(|e| match e {
                Entry::Tool { raw, .. } => Some(raw.as_str()),
                _ => None,
            })
            .expect("tool entry");
        assert!(raw.len() <= RAW_DETAILS_MAX_BYTES, "len={}", raw.len());
        let body = raw.strip_prefix("get_node\n").expect("header prefix");
        let (kept, omitted) = split_omitted_marker(body).expect("omission marker");
        assert_eq!(kept + omitted, total_len, "total={total_len}, kept={kept}, omitted={omitted}");
    }
}

#[test]
fn list_commands_summaries_use_structured_localized_counts() {
    use crate::chat::format_step_summary;
    use figcraft_agent::StepSummary;

    let en = include_str!("../locales/en.toml");
    for key in ["\"No commands\" =", "\"1 command\" =", "\"{count} commands\" ="] {
        assert!(en.contains(key), "missing catalog key {key}");
    }

    let cases = [
        ("27 commands (id — label [menu]):\n...", StepSummary::Commands(27), "27 commands"),
        ("1 commands (id — label [menu]):\n...", StepSummary::Commands(1), "1 command"),
        ("no command matches `bogus`", StepSummary::Commands(0), "No commands"),
    ];
    for (payload, want_summary, want_text) in cases {
        let parsed = figcraft_agent::step_summary("list_commands", payload, true);
        assert_eq!(parsed, want_summary, "{payload}");
        assert!(!matches!(parsed, StepSummary::Text(_)), "must not fall back to raw StepSummary::Text");
        assert_eq!(format_step_summary(&parsed), want_text, "{payload}");
    }
}

#[test]
fn new_skill_exposes_named_text_inputs_in_the_agent_pane() {
    use crate::plugins_browse_tests::{centre, click, named};
    use egui::accesskit::Role;

    let mut u = crate::layers_drag_tests::Ui::new(figcraft_engine::Session::new());
    u.ctx.enable_accesskit();
    u.app.ui.left_tab = crate::LeftTab::Agent;
    u.app.ui.left_collapsed = false;
    u.frame(vec![]);
    u.app.chat.skills_open = true;
    u.frame(vec![]);
    let new = named(&mut u, "New skill");
    click(&mut u, centre(new.first().expect("the Skills list offers New skill")));
    u.frame(vec![]);

    // The Design pane has a separate field called Name.
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let pane = nodes.iter().find(|(_, n)| n.role() == Role::Pane && n.label() == Some("Agent")).and_then(|(_, n)| n.bounds()).unwrap();
    let inside = |b: egui::accesskit::Rect| b.x0 >= pane.x0 && b.x1 <= pane.x1 && b.y0 >= pane.y0 && b.y1 <= pane.y1;
    for (name, role) in [("Name", Role::TextInput), ("When to use it", Role::TextInput), ("Instructions", Role::MultilineTextInput)] {
        let field = nodes.iter().find(|(_, n)| n.label() == Some(name) && n.bounds().is_some_and(inside)).expect("named skill field");
        assert_eq!(field.1.role(), role, "{name}");
    }
}

#[test]
fn comment_resolve_renders_reopened_and_resolved_states() {
    use crate::chat::format_step_title;
    use figcraft_agent::StepTitle;

    let cases = [
        (json!({"id": 1, "resolved": false}), true, StepTitle::ReopenedComment, "Reopened comment"),
        (json!({"id": 1, "resolved": false}), false, StepTitle::ReopenedComment, "Reopen comment"),
        (json!({"id": 1, "resolved": true}), true, StepTitle::ResolvedComment, "Resolved comment"),
        (json!({"id": 1}), true, StepTitle::ResolvedComment, "Resolved comment"),
    ];

    for (idx, (params, ok, want_title, want_text)) in cases.into_iter().enumerate() {
        let mut chat = Chat::default();
        let id = format!("cr-{idx}");
        chat.apply(ChatEvent::ToolStart {
            id: id.clone(),
            name: "run_command".into(),
            args: json!({"command": "comment.resolve", "params": params}),
        });
        chat.apply(ChatEvent::ToolEnd { id, name: "run_command".into(), ok, title: "comment.resolve".into(), text: "{}".into(), summary: None });
        match &chat.entries[0] {
            Entry::Tool { step_title, state, .. } => {
                assert_eq!(step_title.as_ref(), Some(&want_title));
                assert_eq!(format_step_title(&want_title, *state), want_text);
            }
            _ => panic!("expected a tool entry"),
        }
    }

    // Verify rendered AccessKit label inside an expanded tool group.
    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.chat.ensure_loaded(None);
    let run = |app: &mut crate::FigApp, events: Vec<egui::Event>| {
        let input =
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(280.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| crate::chat::panel(app, ui));
        out.textures_delta.clear();
        out.platform_output.accesskit_update.expect("AccessKit update")
    };
    let _ = run(&mut app, vec![]);
    app.chat.apply(ChatEvent::ToolStart {
        id: "reopen-1".into(),
        name: "run_command".into(),
        args: json!({"command": "comment.resolve", "params": {"id": 9, "resolved": false}}),
    });
    app.chat.apply(ChatEvent::ToolEnd {
        id: "reopen-1".into(),
        name: "run_command".into(),
        ok: true,
        title: "comment.resolve".into(),
        text: "{}".into(),
        summary: None,
    });
    let update = run(&mut app, vec![]);
    let group_at = update
        .nodes
        .iter()
        .find_map(|(_, n)| {
            (n.role() == egui::accesskit::Role::Button && n.label() == Some("1 step")).then(|| {
                let b = n.bounds()?;
                Some(egui::Pos2::new(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
            })?
        })
        .expect("1 step button");
    for pressed in [true, false] {
        let _ = run(
            &mut app,
            vec![
                egui::Event::PointerMoved(group_at),
                egui::Event::PointerButton { pos: group_at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
            ],
        );
    }
    let expanded = run(&mut app, vec![]);
    assert!(expanded.nodes.iter().any(|(_, n)| n.label().or_else(|| n.value()) == Some("Reopened comment")));
}

#[test]
fn export_assets_renders_listings_and_exports_distinctly() {
    use crate::chat::{format_step_summary, format_step_title};
    use figcraft_agent::{StepSummary, StepTitle};

    // Dry-run `export_assets` with `dir` still lists assets rather than exporting.
    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolStart { id: "ea-dry".into(), name: "export_assets".into(), args: json!({"dryRun": true, "dir": "/tmp/out"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "ea-dry".into(),
        name: "export_assets".into(),
        ok: true,
        title: "export_assets".into(),
        text: r#"{"assets":[{"id":1},{"id":2}],"skipped":[]}"#.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { step_title, step_summary, state, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::ListedAssets));
            assert_eq!(format_step_title(&StepTitle::ListedAssets, *state), "Listed assets");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::AssetsListed(2)));
            assert_eq!(format_step_summary(&StepSummary::AssetsListed(2)), "2 assets listed");
        }
        _ => panic!("expected a tool entry"),
    }

    // Actual export with `dir` reports exported/up-to-date counts.
    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolStart { id: "ea-write".into(), name: "export_assets".into(), args: json!({"dir": "/tmp/out"}) });
    chat.apply(ChatEvent::ToolEnd {
        id: "ea-write".into(),
        name: "export_assets".into(),
        ok: true,
        title: "export_assets".into(),
        text: r#"{"assets":[{"id":1},{"id":2},{"id":3}],"skipped":[],"dir":"/tmp/out","written":2,"reused":1}"#.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { step_title, step_summary, state, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::ExportedAssets));
            assert_eq!(format_step_title(&StepTitle::ExportedAssets, *state), "Exported assets");
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::AssetsExported { written: 2, reused: 1 }));
            assert_eq!(format_step_summary(&StepSummary::AssetsExported { written: 2, reused: 1 }), "2 exported, 1 up to date");
        }
        _ => panic!("expected a tool entry"),
    }

    // `run_command("file.exportAssets")` without `dir` lists; with `dir` exports.
    for (params, payload, want_title, want_summary) in [
        (json!({"ids": [1]}), r#"{"assets":[{"id":1}],"skipped":[]}"#, StepTitle::ListedAssets, StepSummary::AssetsListed(1)),
        (
            json!({"ids": [1], "dir": "/tmp/out"}),
            r#"{"assets":[{"id":1}],"skipped":[],"dir":"/tmp/out","written":0,"reused":1}"#,
            StepTitle::ExportedAssets,
            StepSummary::AssetsExported { written: 0, reused: 1 },
        ),
    ] {
        let mut chat = Chat::default();
        chat.apply(ChatEvent::ToolStart {
            id: "fea".into(),
            name: "run_command".into(),
            args: json!({"command": "file.exportAssets", "params": params}),
        });
        chat.apply(ChatEvent::ToolEnd {
            id: "fea".into(),
            name: "run_command".into(),
            ok: true,
            title: "file.exportAssets".into(),
            text: payload.into(),
            summary: None,
        });
        match &chat.entries[0] {
            Entry::Tool { step_title, step_summary, .. } => {
                assert_eq!(step_title.as_ref(), Some(&want_title));
                assert_eq!(step_summary.as_ref(), Some(&want_summary));
            }
            _ => panic!("expected a tool entry"),
        }
    }

    // Orphaned `ToolEnd` (no `ToolStart` args) corrects title to `ListedAssets` from payload.
    let mut chat = Chat::default();
    chat.apply(ChatEvent::ToolEnd {
        id: "orphan-ea".into(),
        name: "export_assets".into(),
        ok: true,
        title: "export_assets".into(),
        text: r#"{"assets":[],"skipped":[]}"#.into(),
        summary: None,
    });
    match &chat.entries[0] {
        Entry::Tool { step_title, step_summary, .. } => {
            assert_eq!(step_title.as_ref(), Some(&StepTitle::ListedAssets));
            assert_eq!(step_summary.as_ref(), Some(&StepSummary::AssetsListed(0)));
        }
        _ => panic!("expected a tool entry"),
    }
    assert_eq!(format_step_title(&StepTitle::ListedAssets, ToolState::Failed), "List assets");
}
