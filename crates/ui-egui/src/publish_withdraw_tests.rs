//! The publish form tells the publish what an unchecked asset the last version offered is: one to
//! stop offering, which the publish refuses to infer from `include` alone.

use figcraft_engine::Session;
use serde_json::json;

fn click_text(u: &mut crate::layers_drag_tests::Ui, text: &str) {
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let at = crate::live_tests::text_center(&shapes, text);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

#[test]
fn unchecking_an_offered_style_publishes_without_it() {
    let mut s = Session::new();
    for name in ["Alpha", "Beta"] {
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    }
    s.execute("library.publish", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    click_text(&mut u, "Beta");
    click_text(&mut u, "Publish changes");
    let doc = u.app.session.doc().unwrap();
    let m = &doc.published.as_ref().unwrap().manifest;
    assert_eq!(m.version, 2, "published");
    let offered = |name: &str| m.styles.iter().any(|st| st.name == name && st.published);
    assert!(offered("Alpha") && !offered("Beta"), "{:?}", m.styles);
}

/// Two files whose components share ids each keep their own checked rows and description: a
/// choice made in one and left unpublished neither shows in nor publishes with the other.
#[test]
fn each_file_keeps_its_own_publish_choices() {
    use egui::Event;
    let mut s = Session::empty();
    let mut ids = Vec::new();
    for file in ["One", "Two"] {
        s.execute("file.new", &json!({"name": file})).unwrap();
        for name in ["Card", "Badge"] {
            let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": name})).unwrap();
            ids.push(s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone());
        }
    }
    assert_eq!(ids[..2], ids[2..], "the files' components share ids");
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.app.run("doc.switch", json!({"index": 0}));
    u.frame(vec![]);
    // Clicks the text `text` that `key` ranks first.
    let click_first = |u: &mut crate::layers_drag_tests::Ui, text: &str, key: fn(egui::Pos2) -> f32| {
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let (_, p, size) =
            crate::live_tests::texts(&shapes).into_iter().filter(|(t, ..)| t == text).min_by(|a, b| key(a.1).total_cmp(&key(b.1))).unwrap();
        u.button(p + size / 2.0, true);
        u.button(p + size / 2.0, false);
        u.frame(vec![]);
    };
    // The form's row, not the frame's title on the canvas to its right.
    click_first(&mut u, "Card", |p| p.x);
    click_text(&mut u, "Description (optional)");
    u.frame(vec![Event::Text("Card retired".into())]);
    // The file tab (the strip on top), clicked while the description is still being typed.
    click_first(&mut u, "Two", |p| p.y);
    assert_eq!(u.app.session.docs[u.app.session.active].doc.name, "Two", "the tab switched files");
    let manifest = |u: &crate::layers_drag_tests::Ui, i: usize| u.app.session.docs[i].doc.published.as_ref().map(|p| p.manifest.clone());
    let offered = |m: &figcraft_doc::LibraryManifest, name: &str| m.components.iter().any(|c| c.name == name && c.published);

    click_text(&mut u, "Publish");
    let two = manifest(&u, 1).expect("the second file published");
    assert!(offered(&two, "Card") && offered(&two, "Badge"), "{:?}", two.components);
    assert!(two.description.is_empty(), "{:?}", two.description);
    assert!(manifest(&u, 0).is_none(), "the first file is not published");

    click_first(&mut u, "One", |p| p.y);
    click_text(&mut u, "Publish");
    let one = manifest(&u, 0).expect("the first file published");
    assert!(!offered(&one, "Card") && offered(&one, "Badge"), "{:?}", one.components);
    assert_eq!(one.description, "Card retired");
}

#[test]
fn the_form_names_the_guidelines_that_go_along() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("node.create", &json!({"type": "document", "name": "Voice", "markdown": "Short sentences."})).unwrap();
    s.execute("node.create", &json!({"type": "document", "name": "_Notes", "markdown": "Not ready."})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let texts = crate::live_tests::texts(&shapes);
    assert!(texts.iter().any(|(t, _, _)| t == "Guidelines"), "a Guidelines section");
    let hint = texts.iter().map(|(t, _, _)| t).find(|t| t.starts_with("Published with the library")).expect("the documents that go along");
    assert!(hint.contains("Voice") && !hint.contains("_Notes"), "{hint}");
}

/// #4383: reopening a published file whose v1 offered only A keeps B unchecked in Assets ▸ Libraries,
/// so publishing changes without touching the checkboxes still offers only A.
#[test]
fn republish_form_keeps_previously_unselected_component_unchecked() {
    let mut s = Session::new();
    let mut ids = Vec::new();
    for (name, x) in [("A", 0), ("B", 100)] {
        let f = s.execute("frame.create", &json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})).unwrap();
        ids.push(s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone());
    }
    s.execute("library.publish", &json!({"include": ["A"]})).unwrap();
    // Simulate editing A and opening the Assets ▸ Libraries form in a fresh UI session.
    s.execute("node.set", &json!({"id": ids[0], "props": {"opacity": 0.78}})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    click_text(&mut u, "Publish changes");
    let doc = u.app.session.doc().unwrap();
    let m = &doc.published.as_ref().unwrap().manifest;
    assert_eq!(m.version, 2, "published v2");
    let offered = |name: &str| m.components.iter().any(|c| c.name == name && c.published);
    assert!(offered("A") && !offered("B"), "B stayed unchecked on republish: {:?}", m.components);
}

#[derive(Default)]
struct ServerState {
    session: u64,
    events: Vec<(u64, figcraft_engine::live::Event)>,
    fetches: Vec<String>,
    server_library: Option<Vec<u8>>,
    published: Vec<Vec<u8>>,
    held_inventory: Option<figcraft_engine::live::Event>,
}

struct ScriptedServer(std::sync::Arc<std::sync::Mutex<ServerState>>);

impl figcraft_engine::live::LiveLink for ScriptedServer {
    fn host(&mut self, _: u64, _: figcraft_engine::live::HostOptions) -> Result<figcraft_engine::live::SessionInfo, String> {
        Err("unused".into())
    }

    fn join(&mut self, session: u64, _: &str, _: &str) -> Result<(), String> {
        self.0.lock().unwrap().session = session;
        Ok(())
    }

    fn leave(&mut self, _: u64) {}

    fn presence(&mut self, _: u64, _: &figcraft_engine::live::Presence) {}

    fn send(&mut self, _: u64, _: figcraft_engine::figcraft_collab::message::ClientMsg) {}

    fn poll(&mut self) -> Vec<(u64, figcraft_engine::live::Event)> {
        std::mem::take(&mut self.0.lock().unwrap().events)
    }

    fn library_background(&mut self, jobs: Vec<(String, figcraft_engine::figcraft_collab::message::LibraryReq)>) -> bool {
        let mut st = self.0.lock().unwrap();
        for (link, _) in jobs {
            st.fetches.push(link);
        }
        true
    }

    fn background(&mut self, job: u64, req: figcraft_engine::live::NetRequest) -> bool {
        use figcraft_engine::figcraft_collab::message::{LibraryReply, LibraryReq};
        use figcraft_engine::live::{Event as LiveEvent, NetReply, NetRequest};
        let NetRequest::Library { req, .. } = req else { return false };
        let mut st = self.0.lock().unwrap();
        let reply = match req {
            LibraryReq::Usage => Ok(LibraryReply::Usage(vec![])),
            LibraryReq::Detached => Ok(LibraryReply::Detached(vec![])),
            LibraryReq::Assets => Ok(LibraryReply::Assets(vec![])),
            LibraryReq::Actions => Ok(LibraryReply::Actions(vec![])),
            LibraryReq::AssetActions => Ok(LibraryReply::AssetActions(vec![])),
            LibraryReq::Fetch { have, .. } => {
                let reply = match &st.server_library {
                    Some(bytes) => {
                        let version = figcraft_engine::library_server::read_archive(bytes).unwrap().manifest.version;
                        Ok(LibraryReply::Library { version, archive: bytes.clone() })
                    }
                    None => Ok(LibraryReply::Empty),
                };
                if have.is_some() {
                    st.held_inventory = Some(LiveEvent::Net { job, reply: Box::new(NetReply::Library(reply)) });
                    return true;
                }
                reply
            }
            LibraryReq::Publish { archive } => {
                let version = figcraft_engine::library_server::read_archive(&archive).unwrap().manifest.version;
                st.published.push(archive.clone());
                st.server_library = Some(archive);
                Ok(LibraryReply::Published { version })
            }
            _ => Err("unexpected request".into()),
        };
        st.events.push((0, LiveEvent::Net { job, reply: Box::new(NetReply::Library(reply)) }));
        true
    }
}

fn server_ui_for_doc(
    mut doc: figcraft_doc::Document,
    server_library: Option<Vec<u8>>,
) -> (crate::layers_drag_tests::Ui, std::sync::Arc<std::sync::Mutex<ServerState>>, String) {
    use figcraft_engine::figcraft_collab::message::{ClientMsg, ServerMsg};
    use figcraft_engine::figcraft_collab::{Client, Limits, Outgoing, Server};
    use figcraft_engine::live::{Access, Event as LiveEvent};

    doc.published = None;
    let link = "figcraft://join?host=127.0.0.1:47900&file=f&token=t".to_string();
    let mut server = Server::new(doc, "", Limits::default());
    let ClientMsg::Hello(host) = Client::hello("f", "", "Hana", "") else { panic!("no hello") };
    server.join(host).unwrap();
    let ClientMsg::Hello(me) = Client::hello("f", "", "Ada", "") else { panic!("no hello") };
    let (me_id, outs) = server.join_as(me, Access::Edit).unwrap();
    let welcome = outs.into_iter().find_map(|o| if let Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap();
    let info = figcraft_engine::live::SessionInfo {
        role: figcraft_engine::live::Role::Guest,
        me: me_id,
        name: "Ada".into(),
        color: "#14AE5C".into(),
        file_name: "Shared".into(),
        pages: vec![],
        link: link.clone(),
        url: String::new(),
        address: "127.0.0.1:47900".into(),
        network: false,
        access: Access::Edit,
        view: None,
        comment: None,
    };

    let state = std::sync::Arc::new(std::sync::Mutex::new(ServerState { server_library, ..Default::default() }));
    let mut s = Session::new();
    s.live.install(Box::new(ScriptedServer(state.clone())));
    s.execute("collab.join", &json!({"link": link})).unwrap();
    let sid = state.lock().unwrap().session;
    {
        let mut st = state.lock().unwrap();
        st.events.push((sid, LiveEvent::Welcome { info, peers: vec![] }));
        st.events.push((sid, LiveEvent::Sync(welcome)));
    }

    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.frame(vec![]);
    assert_eq!(u.app.session.server_link().as_deref(), Some(link.as_str()));
    assert!(u.app.session.doc().unwrap().published.is_none(), "live server file has no local publication");
    assert!(u.app.session.libraries.cached(&link).is_none(), "server library cache starts empty");
    (u, state, link)
}

fn a11y_nodes(u: &mut crate::layers_drag_tests::Ui) -> Vec<egui::accesskit::Node> {
    u.ctx.enable_accesskit();
    u.frame_output(vec![]).platform_output.accesskit_update.expect("AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

fn button_disabled(nodes: &[egui::accesskit::Node], label: &str) -> bool {
    nodes.iter().find(|n| n.role() == egui::accesskit::Role::Button && n.label() == Some(label)).expect("button in AccessKit").is_disabled()
}

fn checkbox_state(nodes: &[egui::accesskit::Node], label: &str) -> Option<egui::accesskit::Toggled> {
    nodes.iter().find(|n| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some(label)).expect("checkbox in AccessKit").toggled()
}

fn checkbox_disabled(nodes: &[egui::accesskit::Node], label: &str) -> bool {
    nodes.iter().find(|n| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some(label)).expect("checkbox in AccessKit").is_disabled()
}

fn offered_component(m: &figcraft_doc::LibraryManifest, name: &str) -> bool {
    m.components.iter().any(|c| c.name == name && c.published)
}

#[test]
fn server_publish_form_waits_for_server_library_before_enabling_republish() {
    use egui::accesskit::{Role, Toggled};
    use figcraft_engine::figcraft_collab::message::LibraryReply;
    use figcraft_engine::live::Event as LiveEvent;

    // Build a v1 server library archive offering only A (excluding B), then edit A in that file.
    let mut publisher = Session::new();
    let mut a_id = None;
    for (name, x) in [("A", 0), ("B", 100)] {
        let f = publisher.execute("frame.create", &json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})).unwrap();
        let c = publisher.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone();
        if name == "A" {
            a_id = Some(c);
        }
    }
    publisher.execute("library.publish", &json!({"include": ["A"]})).unwrap();
    let v1_lib = publisher.doc().unwrap().published.clone().unwrap();
    let v1_archive = figcraft_engine::library_server::archive(&v1_lib).unwrap();
    publisher.execute("node.set", &json!({"id": a_id.unwrap(), "props": {"opacity": 0.78}})).unwrap();
    let edited_doc = publisher.doc().unwrap().clone();

    let (mut u, state, link) = server_ui_for_doc(edited_doc.clone(), Some(v1_archive.clone()));
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;

    // (a) While fetching: background fetch started, Publish to server and checkboxes are disabled
    // and click-inert (clicking B while loading cannot pollute `form.picked`).
    let nodes = a11y_nodes(&mut u);
    assert_eq!(state.lock().unwrap().fetches, vec![link.clone()]);
    assert!(button_disabled(&nodes, "Publish to server"), "disabled while loading");
    assert!(checkbox_disabled(&nodes, "A") && checkbox_disabled(&nodes, "B"), "checkboxes disabled while loading");
    assert!(nodes.iter().any(|n| n.role() == Role::Status && n.label() == Some("Fetching from the server…")));
    click_text(&mut u, "B");
    click_text(&mut u, "Publish to server");
    assert!(state.lock().unwrap().published.is_empty(), "clicking disabled Publish to server does nothing");

    // On fetch failure: stays disabled with error announced and Try again retries the fetch.
    state.lock().unwrap().events.push((0, LiveEvent::Library { link: link.clone(), reply: Err("server offline".into()) }));
    let nodes = a11y_nodes(&mut u);
    assert!(button_disabled(&nodes, "Publish to server"), "disabled after fetch failure");
    assert!(checkbox_disabled(&nodes, "B"), "checkboxes stay disabled on fetch failure");
    assert!(nodes.iter().any(|n| n.role() == Role::Status && n.label().is_some_and(|l| l.contains("server offline"))));
    click_text(&mut u, "B");
    click_text(&mut u, "Try again");
    assert_eq!(state.lock().unwrap().fetches.len(), 2, "Try again re-fetches");

    // (b) Server library finishes loading: A is checked, B is unchecked, and publishing keeps B out.
    state
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link.clone(), reply: Ok(LibraryReply::Library { version: 1, archive: v1_archive }) }));
    let nodes = a11y_nodes(&mut u);
    assert!(!button_disabled(&nodes, "Publish to server"), "enabled once server library loads");
    assert_eq!(checkbox_state(&nodes, "A"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::False), "previously excluded B stays unchecked");

    click_text(&mut u, "Publish to server");
    u.frame(vec![]);
    u.frame(vec![]);
    let published = state.lock().unwrap().published.clone();
    assert_eq!(published.len(), 1, "published v2 to server");
    let v2 = figcraft_engine::library_server::read_archive(&published[0]).unwrap();
    assert_eq!(v2.manifest.version, 2);
    assert!(offered_component(&v2.manifest, "A") && !offered_component(&v2.manifest, "B"), "{:?}", v2.manifest.components);

    // (c) When the server has no library published yet (`LibraryReply::Empty`), Publish to server
    // enables with default selection (both A and B checked).
    let (mut u_new, state_new, link_new) = server_ui_for_doc(edited_doc, None);
    u_new.app.ui.left_tab = crate::LeftTab::Assets;
    u_new.app.ui.libraries = true;
    let nodes = a11y_nodes(&mut u_new);
    assert!(button_disabled(&nodes, "Publish to server"), "disabled until Empty reply arrives");

    state_new.lock().unwrap().events.push((0, LiveEvent::Library { link: link_new, reply: Ok(LibraryReply::Empty) }));
    let nodes = a11y_nodes(&mut u_new);
    assert!(!button_disabled(&nodes, "Publish to server"), "enabled once server answers Empty");
    assert_eq!(checkbox_state(&nodes, "A"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::True));

    click_text(&mut u_new, "Publish to server");
    u_new.frame(vec![]);
    u_new.frame(vec![]);
    let published_new = state_new.lock().unwrap().published.clone();
    assert_eq!(published_new.len(), 1, "published v1 to server");
    let v1_new = figcraft_engine::library_server::read_archive(&published_new[0]).unwrap();
    assert_eq!(v1_new.manifest.version, 1);
    assert!(offered_component(&v1_new.manifest, "A") && offered_component(&v1_new.manifest, "B"), "{:?}", v1_new.manifest.components);
}

#[test]
fn server_publish_form_fetches_server_library_despite_stale_local_publication() {
    use egui::accesskit::Toggled;
    use figcraft_engine::figcraft_collab::message::LibraryReply;
    use figcraft_engine::live::Event as LiveEvent;

    // Even when the open document still carries a stale local `doc.published` (offering A and B
    // at v1), a server file with an empty cache must fetch the server's newer v2 (offering only A,
    // excluding B), stay disabled until v2 loads, and then leave B unchecked.
    let mut stale_local_session = Session::new();
    let mut stale_a = None;
    for (name, x) in [("A", 0), ("B", 100)] {
        let f = stale_local_session.execute("frame.create", &json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})).unwrap();
        let c = stale_local_session.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone();
        if name == "A" {
            stale_a = Some(c);
        }
    }
    stale_local_session.execute("library.publish", &json!({"include": ["A", "B"]})).unwrap();
    let local_v1 = stale_local_session.doc().unwrap().published.clone().unwrap();
    assert!(offered_component(&local_v1.manifest, "A") && offered_component(&local_v1.manifest, "B"));

    stale_local_session.execute("library.publish", &json!({"include": ["A"], "exclude": ["B"]})).unwrap();
    let server_v2 = stale_local_session.doc().unwrap().published.clone().unwrap();
    let server_v2_archive = figcraft_engine::library_server::archive(&server_v2).unwrap();
    stale_local_session.execute("node.set", &json!({"id": stale_a.unwrap(), "props": {"opacity": 0.5}})).unwrap();
    let synced_doc = stale_local_session.doc().unwrap().clone();

    let (mut u_stale, state_stale, link_stale) = server_ui_for_doc(synced_doc, Some(server_v2_archive.clone()));
    u_stale.app.session.doc_mut().unwrap().published = Some(local_v1);
    u_stale.app.ui.left_tab = crate::LeftTab::Assets;
    u_stale.app.ui.libraries = true;

    let nodes = a11y_nodes(&mut u_stale);
    assert_eq!(state_stale.lock().unwrap().fetches, vec![link_stale.clone()], "fetches server library despite local doc.published");
    assert!(button_disabled(&nodes, "Publish to server"), "disabled until server v2 loads");

    state_stale
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link_stale, reply: Ok(LibraryReply::Library { version: 2, archive: server_v2_archive }) }));
    let nodes = a11y_nodes(&mut u_stale);
    assert!(!button_disabled(&nodes, "Publish to server"));
    assert_eq!(checkbox_state(&nodes, "A"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::False), "server v2 overrides stale local v1");
}

#[test]
fn server_rejects_a_form_left_open_across_another_editors_withdrawal() {
    use egui::accesskit::Toggled;
    use figcraft_engine::figcraft_collab::message::LibraryReply;
    use figcraft_engine::library_server::{archive, read_archive};
    use figcraft_engine::live::Event as LiveEvent;

    let mut other = Session::new();
    for name in ["A", "B"] {
        let f = other.execute("frame.create", &json!({"name":name,"width":60,"height":40})).unwrap();
        other.execute("component.create", &json!({"ids":[f["id"]]})).unwrap();
    }
    other.execute("library.publish", &json!({})).unwrap();
    let doc = other.doc().unwrap();
    let v1 = archive(doc.published.as_ref().unwrap()).unwrap();
    let (mut u, state, link) = server_ui_for_doc(doc.clone(), Some(v1.clone()));
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    state.lock().unwrap().events.push((0, LiveEvent::Library { link: link.clone(), reply: Ok(LibraryReply::Library { version: 1, archive: v1 }) }));
    let nodes = a11y_nodes(&mut u);
    for name in ["A", "B"] {
        assert_eq!(checkbox_state(&nodes, name), Some(Toggled::True));
    }

    // The second editor publishes through the same server without notifying the open form.
    other.live.install(Box::new(ScriptedServer(state.clone())));
    other.start_background("library.publishToServer", json!({"server":link,"exclude":["B"]})).unwrap();
    other.live_poll();
    other.live_poll();
    assert_eq!(other.take_background_done().unwrap().1.unwrap()["version"], 2);
    assert_eq!(checkbox_state(&a11y_nodes(&mut u), "B"), Some(Toggled::True));
    click_text(&mut u, "Publish to server");
    let nodes = a11y_nodes(&mut u);
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("server library changed")));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::False), "the rejected form refreshes from the command's fetch");
    let st = state.lock().unwrap();
    assert_eq!(st.published.len(), 1, "only the other editor uploaded an archive");
    let kept = read_archive(st.server_library.as_ref().unwrap()).unwrap();
    assert!(offered_component(&kept.manifest, "A") && !offered_component(&kept.manifest, "B"));
}

#[test]
fn reopening_server_libraries_refreshes_cached_publication_and_empty_without_loop() {
    use egui::accesskit::Toggled;
    use figcraft_engine::figcraft_collab::message::LibraryReply;
    use figcraft_engine::live::Event as LiveEvent;

    let mut publisher = Session::new();
    let mut a_id = None;
    for (name, x) in [("A", 0), ("B", 100)] {
        let f = publisher.execute("frame.create", &json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})).unwrap();
        let c = publisher.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone();
        if name == "A" {
            a_id = Some(c);
        }
    }
    publisher.execute("library.publish", &json!({"include": ["A", "B"]})).unwrap();
    let v1_archive = figcraft_engine::library_server::archive(publisher.doc().unwrap().published.as_ref().unwrap()).unwrap();
    publisher.execute("library.publish", &json!({"include": ["A"], "exclude": ["B"]})).unwrap();
    let v2_archive = figcraft_engine::library_server::archive(publisher.doc().unwrap().published.as_ref().unwrap()).unwrap();
    publisher.execute("node.set", &json!({"id": a_id.unwrap(), "props": {"opacity": 0.6}})).unwrap();
    let doc = publisher.doc().unwrap().clone();

    let (mut u, state, link) = server_ui_for_doc(doc.clone(), Some(v1_archive.clone()));
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;

    let _ = a11y_nodes(&mut u);
    assert_eq!(state.lock().unwrap().fetches.len(), 1);
    state
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link.clone(), reply: Ok(LibraryReply::Library { version: 1, archive: v1_archive.clone() }) }));
    let nodes = a11y_nodes(&mut u);
    assert_eq!(checkbox_state(&nodes, "A"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::True));

    // Staying open does not loop fetches every frame.
    for _ in 0..4 {
        u.frame(vec![]);
    }
    assert_eq!(state.lock().unwrap().fetches.len(), 1, "no per-frame fetch loop while open");

    // Show usage starts on v1. Delay its inventory until after a remote withdrawal and reopen.
    click_text(&mut u, "Show usage");
    for _ in 0..6 {
        if state.lock().unwrap().held_inventory.is_some() {
            break;
        }
        u.frame(vec![]);
    }
    let inventory = state.lock().unwrap().held_inventory.take().expect("usage requested the old inventory");
    state.lock().unwrap().server_library = Some(v2_archive.clone());
    u.app.ui.libraries = false;
    u.frame(vec![]);
    u.app.ui.libraries = true;
    let nodes = a11y_nodes(&mut u);
    assert_eq!(state.lock().unwrap().fetches.len(), 2, "reopening triggers a fresh fetch");
    assert!(button_disabled(&nodes, "Publish to server"), "disabled while refreshing");
    assert!(checkbox_disabled(&nodes, "B"), "checkboxes disabled while refreshing");
    state.lock().unwrap().events.push((0, inventory));
    let nodes = a11y_nodes(&mut u);
    assert!(!u.app.session.waiting_for("library.usage"));
    assert!(button_disabled(&nodes, "Publish to server"), "the old usage inventory cannot complete the form's refresh");
    assert!(checkbox_disabled(&nodes, "B"));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(state.lock().unwrap().fetches.len(), 2, "no per-frame fetch loop while refreshing");

    state
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link.clone(), reply: Ok(LibraryReply::Library { version: 2, archive: v2_archive.clone() }) }));
    let nodes = a11y_nodes(&mut u);
    assert!(!button_disabled(&nodes, "Publish to server"));
    assert_eq!(checkbox_state(&nodes, "A"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::False), "remote withdrawal of B is picked up");

    // Reopening also refreshes a cached `Empty` reply and ignores stale in-flight replies.
    let (mut u_empty, state_empty, link_empty) = server_ui_for_doc(doc, None);
    u_empty.app.ui.left_tab = crate::LeftTab::Assets;
    u_empty.app.ui.libraries = true;
    let _ = a11y_nodes(&mut u_empty);
    assert_eq!(state_empty.lock().unwrap().fetches.len(), 1);
    state_empty.lock().unwrap().events.push((0, LiveEvent::Library { link: link_empty.clone(), reply: Ok(LibraryReply::Empty) }));
    let nodes = a11y_nodes(&mut u_empty);
    assert!(!button_disabled(&nodes, "Publish to server"));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::True));

    u_empty.app.ui.libraries = false;
    u_empty.frame(vec![]);
    u_empty.app.ui.libraries = true;
    let _ = a11y_nodes(&mut u_empty);
    assert_eq!(state_empty.lock().unwrap().fetches.len(), 2, "cached Empty is revalidated on reopen");
    // Close and reopen again while fetch #2 is still in flight; fetch #2's stale v1 must be ignored.
    u_empty.app.ui.libraries = false;
    u_empty.frame(vec![]);
    u_empty.app.ui.libraries = true;
    let _ = a11y_nodes(&mut u_empty);
    assert_eq!(state_empty.lock().unwrap().fetches.len(), 3);
    state_empty
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link_empty.clone(), reply: Ok(LibraryReply::Library { version: 1, archive: v1_archive }) }));
    let nodes = a11y_nodes(&mut u_empty);
    assert!(button_disabled(&nodes, "Publish to server"), "stale in-flight reply does not enable publish");
    state_empty
        .lock()
        .unwrap()
        .events
        .push((0, LiveEvent::Library { link: link_empty, reply: Ok(LibraryReply::Library { version: 2, archive: v2_archive }) }));
    let nodes = a11y_nodes(&mut u_empty);
    assert!(!button_disabled(&nodes, "Publish to server"));
    assert_eq!(checkbox_state(&nodes, "B"), Some(Toggled::False));
}

#[test]
fn server_publish_form_preserves_description_draft_when_server_reply_arrives() {
    use egui::Event;
    use figcraft_engine::figcraft_collab::message::LibraryReply;
    use figcraft_engine::live::Event as LiveEvent;

    let mut publisher = Session::new();
    let f = publisher.execute("frame.create", &json!({"x": 0, "y": 0, "width": 60, "height": 40, "name": "A"})).unwrap();
    let a = publisher.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone();
    publisher.execute("library.publish", &json!({"description": "Old server description"})).unwrap();
    let v1_archive = figcraft_engine::library_server::archive(publisher.doc().unwrap().published.as_ref().unwrap()).unwrap();
    publisher.execute("node.set", &json!({"id": a, "props": {"opacity": 0.7}})).unwrap();
    let doc = publisher.doc().unwrap().clone();

    let (mut u, state, link) = server_ui_for_doc(doc, Some(v1_archive.clone()));
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);

    // Type a draft while the server publication is still loading.
    click_text(&mut u, "Description (optional)");
    u.frame(vec![Event::Text("My new draft".into())]);

    // Deliver the server reply while the description field is still focused.
    state.lock().unwrap().events.push((0, LiveEvent::Library { link, reply: Ok(LibraryReply::Library { version: 1, archive: v1_archive }) }));
    u.frame(vec![]);

    let nodes = a11y_nodes(&mut u);
    assert!(
        nodes.iter().any(|n| n.value() == Some("My new draft")),
        "focused description draft must survive arriving server reply: {:?}",
        nodes.iter().filter_map(|n| n.value()).collect::<Vec<_>>()
    );

    // Submitting via AccessKit `Action::Click` without blurring the text field still sends the
    // uncommitted typing draft and clears the field draft afterward.
    let btn_id = {
        u.ctx.enable_accesskit();
        u.frame_output(vec![])
            .platform_output
            .accesskit_update
            .expect("AccessKit update")
            .nodes
            .into_iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("Publish to server"))
            .expect("Publish to server button")
            .0
    };
    let req = egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Click,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: btn_id,
        data: None,
    };
    u.frame(vec![Event::AccessKitActionRequest(req)]);
    u.frame(vec![]);
    u.frame(vec![]);
    let published = state.lock().unwrap().published.clone();
    assert_eq!(published.len(), 1);
    let v2 = figcraft_engine::library_server::read_archive(&published[0]).unwrap();
    assert_eq!(v2.manifest.description, "My new draft");
}

#[test]
fn reused_excluded_style_and_collection_ids_are_checked_in_form() {
    use egui::accesskit::Toggled;

    let mut s = Session::new();
    let alpha =
        s.execute("style.create", &json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]})).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
    let beta = s.execute("style.create", &json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let coll_a = s.execute("variable.createCollection", &json!({"name": "CollA"})).unwrap()["id"].as_str().unwrap().to_string();
    let coll_b = s.execute("variable.createCollection", &json!({"name": "CollB"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("library.publish", &json!({"include": [alpha, coll_a]})).unwrap();

    s.execute("style.delete", &json!({"style": beta})).unwrap();
    let gamma =
        s.execute("style.create", &json!({"type": "paint", "name": "Gamma", "value": [{"type": "solid", "color": "#333333"}]})).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
    assert_eq!(gamma, beta);

    s.execute("variable.deleteCollection", &json!({"collection": coll_b})).unwrap();
    let coll_c = s.execute("variable.createCollection", &json!({"name": "CollC"})).unwrap()["id"].as_str().unwrap().to_string();
    assert_eq!(coll_c, coll_b);

    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    let nodes = a11y_nodes(&mut u);
    assert_eq!(checkbox_state(&nodes, "Alpha"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "Gamma"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "CollA"), Some(Toggled::True));
    assert_eq!(checkbox_state(&nodes, "CollC"), Some(Toggled::True));
}
