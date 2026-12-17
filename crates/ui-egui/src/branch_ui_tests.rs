//! The branch review dialog, driven headless (the harness is `present_tests`'): it opens on a
//! branch with a conflict, keeps chosen sides while they still name a conflict, and closes with
//! Escape.

use egui::{Key, pos2};
use figcraft_engine::Session;
use figcraft_engine::branches::Side;
use serde_json::json;

use crate::present_tests::{Ui, id};

#[test]
fn review_dialog_opens_keeps_choices_and_closes() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap());
    let r = id(&s.execute("shape.rectangle", &json!({"x": 20, "y": 20, "width": 50, "height": 50, "parent": f})).unwrap());
    let b = s.execute("branch.create", &json!({"name": "Try"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("fill.set", &json!({"ids": [r], "color": "#FF0000"})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    s.execute("fill.set", &json!({"ids": [r], "color": "#0000FF"})).unwrap();
    s.execute("doc.switch", &json!({"index": 1})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    crate::branch_ui::open(&mut u.app, None);
    let key = format!("{r}/fills");
    if let Some(v) = u.app.ui.branch_review.as_mut() {
        v.picks.insert(key.clone(), Side::Branch);
        v.picks.insert("stale/key".into(), Side::Main);
    }
    u.frames(2, Vec::new);
    let state = &u.app.inspect()["branchReview"];
    assert_eq!(state["id"], json!(b));
    assert_eq!(state["picks"], json!({key: "branch"}), "choices for conflicts that no longer exist are dropped");
    u.key(pos2(700.0, 450.0), Key::Escape);
    u.frame(vec![]);
    assert!(u.app.ui.branch_review.is_none());
}

/// Find the centre of the first painted text shape containing `needle`.
fn find_text(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, needle: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Vec(v) => v.iter().find_map(|s| walk(s, needle)),
            egui::Shape::Text(t) if t.galley.text().contains(needle) => Some(t.pos + t.galley.size() / 2.0),
            _ => None,
        }
    }
    out.shapes.iter().find_map(|c| walk(&c.shape, needle))
}

/// Click at `p` and return the following frame's output.
fn click(u: &mut Ui, p: egui::Pos2) -> egui::FullOutput {
    u.button(p, true);
    u.button(p, false);
    u.frame_output(vec![])
}

/// Press and release `key` on the next frame.
fn press_key(u: &mut Ui, key: Key) {
    u.frame(vec![
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
        egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE },
    ]);
}

/// Collect the AccessKit nodes emitted for the current frame.
fn accesskit_nodes(u: &mut Ui) -> Vec<egui::accesskit::Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn file_header_branch_menu_switches_branches_and_opens_history() {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": "App"})).unwrap();
    let mut u = Ui::new(s);
    let out = u.frame_output(vec![]);
    assert!(find_text(&out, "Main").is_some(), "main file header shows Main");
    assert!(find_text(&out, "Drafts").is_none(), "static Drafts placeholder is gone");

    // Create a branch, then verify the header shows the main file name and the branch name.
    u.run("branch.create", json!({"name": "Try"}));
    let out = u.frame_output(vec![]);
    assert_eq!(u.app.session.active, 1);
    assert!(find_text(&out, "App").is_some(), "branch tab header still names the main file");
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    assert!(btn.height() >= 24.0, "branch menu target is at least 24 pt tall");
    let out = click(&mut u, btn.center());

    // Review and merge is available from the header menu on a branch tab.
    let review_pos = find_text(&out, "Review and merge").expect("Review and merge item");
    click(&mut u, review_pos);
    assert!(u.app.ui.branch_review.is_some());
    u.app.ui.branch_review = None;
    u.frame(vec![]);

    // Switch back to Main from the branch menu.
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    let out = click(&mut u, btn.center());
    let main_item = out
        .shapes
        .iter()
        .rev()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().trim() == "Main" => Some(t.pos + t.galley.size() / 2.0),
            _ => None,
        })
        .expect("Main menu item");
    click(&mut u, main_item);
    assert_eq!(u.app.session.active, 0, "clicking Main switches back to the main file tab");

    // Main now shows the active branch count and opens the branch again from the menu.
    let out = u.frame_output(vec![]);
    assert!(find_text(&out, "Main · 1").is_some(), "header shows active branch count on Main");
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    let out = click(&mut u, btn.center());
    let branch_item = out
        .shapes
        .iter()
        .rev()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().trim() == "Try" => Some(t.pos + t.galley.size() / 2.0),
            _ => None,
        })
        .expect("Try branch menu item");
    click(&mut u, branch_item);
    assert_eq!(u.app.session.active, 1, "clicking a branch switches to it");

    // Create branch… from a branch tab switches to main and opens the branch creation form.
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    let out = click(&mut u, btn.center());
    let create_pos = find_text(&out, "Create branch…").expect("Create branch item");
    click(&mut u, create_pos);
    assert_eq!(u.app.session.active, 0, "Create branch switches to main first");
    assert!(u.app.ui.versions.open);
    assert!(u.app.ui.versions.form.as_ref().is_some_and(|f| f.branch));

    // Close version history, then open it again via Show version history.
    u.app.ui.versions = Default::default();
    u.frame(vec![]);
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    let out = click(&mut u, btn.center());
    let hist_pos = find_text(&out, "Show version history").expect("Show version history item");
    click(&mut u, hist_pos);
    assert!(u.app.ui.versions.open, "Show version history opens the panel");
}

#[test]
fn file_header_branch_menu_keyboard_and_accessibility() {
    use egui::accesskit::{HasPopup, Role};

    let mut s = Session::new();
    let long_name = "Very Long Main File Name That Truncates In Sidebar";
    s.execute("file.rename", &json!({"name": long_name})).unwrap();
    let mut u = Ui::new(s);
    u.run("branch.create", json!({"name": "Try"}));

    let nodes = accesskit_nodes(&mut u);
    assert!(
        nodes.iter().any(|n| n.role() == Role::Label && n.label() == Some(long_name)),
        "branch tab header exposes the full main file name as a non-editable label"
    );
    let expected_tab = format!("Try, branch of {long_name}");
    assert!(
        nodes.iter().any(|n| n.role() == Role::Tab && n.label() == Some(expected_tab.as_str())),
        "branch tab exposes its parent file in its accessible name"
    );
    let btn_node = nodes
        .iter()
        .find(|n| n.role() == Role::Button && n.label() == Some("Try, branches and version history"))
        .expect("branch menu button exposes a name starting with its visible label");
    assert_eq!(btn_node.has_popup(), Some(HasPopup::Menu));
    assert_eq!(btn_node.is_expanded(), Some(false));

    // Focus the branch menu button, open it with Enter, then close it with Escape.
    let btn_id = egui::Id::unique("branch_menu_button");
    u.ctx.memory_mut(|m| m.request_focus(btn_id));
    u.frame(vec![]);
    press_key(&mut u, Key::Enter);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Main", "opening the menu moves focus to its first item");
    let open_nodes = accesskit_nodes(&mut u);
    let open_btn = open_nodes
        .iter()
        .find(|n| n.role() == Role::Button && n.label() == Some("Try, branches and version history"))
        .expect("branch menu button stays named while open");
    assert_eq!(open_btn.is_expanded(), Some(true));

    press_key(&mut u, Key::Escape);
    u.frame(vec![]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Try, branches and version history", "Escape returns focus to the branch menu button");
}

#[test]
fn detached_branch_window_focuses_main_window_and_omits_create_branch() {
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": "App"})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.set_embed_viewports(false);
    u.run("branch.create", json!({"name": "Try"}));
    let main_uid = u.app.session.docs[0].uid;
    let branch_win = crate::windows::open(&mut u.app, &u.ctx, Some(1), None, None).expect("detached branch window");

    u.app.windows.current = branch_win;
    u.app.session.active = 1;
    let run_branch_frame = |u: &mut Ui, events: Vec<egui::Event>| -> egui::FullOutput {
        u.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
            time: Some(u.time),
            events,
            ..Default::default()
        };
        let app = &mut u.app;
        let mut out = u.ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
        out
    };
    let click_branch = |u: &mut Ui, p: egui::Pos2| -> egui::FullOutput {
        let btn = |pressed| {
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ]
        };
        run_branch_frame(u, btn(true));
        run_branch_frame(u, btn(false));
        run_branch_frame(u, vec![])
    };

    run_branch_frame(&mut u, vec![]);
    let btn = u.ctx.read_response(egui::Id::unique("branch_menu_button")).expect("branch menu button").rect;
    let out = click_branch(&mut u, btn.center());
    assert!(find_text(&out, "Create branch…").is_none(), "Create branch is omitted when Main is in another window");

    let main_item = out
        .shapes
        .iter()
        .rev()
        .find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().trim() == "Main" => Some(t.pos + t.galley.size() / 2.0),
            _ => None,
        })
        .expect("Main menu item");
    click_branch(&mut u, main_item);
    assert_eq!(u.app.session.active, 1, "detached window stays on its own branch tab");
    assert_eq!(u.app.windows.focused, 0, "clicking Main focuses the window that owns Main");
    assert_eq!(u.app.windows.active_doc(&u.app.session, 0), Some(main_uid), "Main becomes active in its owning window");
}

#[test]
fn review_dialog_shows_decisions_and_updates_the_merge_warning() {
    let mut s = Session::new();
    s.prefs.user_name = "Lee".into();
    s.execute("branch.create", &json!({"name":"Review"})).unwrap();
    s.execute("branch.requestReview", &json!({"reviewer":"Lee"})).unwrap();
    s.execute("branch.requestChanges", &json!({"note":"Check spacing"})).unwrap();
    let mut u = Ui::new(s);
    crate::branch_ui::open(&mut u.app, None);
    u.frames(2, Vec::new);
    let out = u.frame_output(vec![]);
    assert!(find_text(&out, "Lee · Changes requested").is_some());
    assert!(find_text(&out, "Check spacing").is_some());
    assert!(find_text(&out, "Merge anyway").is_some());
    let approve = find_text(&out, "Approve").unwrap();
    click(&mut u, approve);
    let out = u.frame_output(vec![]);
    assert!(find_text(&out, "Lee · Approved").is_some());
    assert!(find_text(&out, "Merge into main").is_some());
}

#[test]
fn review_dialog_acts_on_its_own_file_with_another_in_front() {
    let mut s = Session::new();
    s.prefs.user_name = "Lee".into();
    let b = s.execute("branch.create", &json!({"name":"Review"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("branch.requestReview", &json!({"reviewer":"Lee"})).unwrap();
    let mut u = Ui::new(s);
    crate::branch_ui::open(&mut u.app, None);
    u.frames(2, Vec::new);
    u.run("file.new", json!({}));
    let front = u.app.session.active;
    u.frames(2, Vec::new);
    let approve = find_text(&u.frame_output(vec![]), "Approve").unwrap();
    let window = u.app.windows.current;
    let shown = u.app.windows.presentation(&u.app.session, window);
    click(&mut u, approve);
    assert_eq!(u.app.session.active, front, "the file in front stays there");
    assert_eq!(u.app.windows.presentation(&u.app.session, window), shown, "and the window never showed another");
    let main = u.app.session.docs.iter().find(|d| d.branches.iter().any(|x| x.id == b)).unwrap();
    assert_eq!(main.branches[0].reviewers["Lee"].decision, figcraft_doc::branch_review::Decision::Approved);
}

#[test]
fn branch_list_marks_the_current_reviewers_invitation() {
    let mut s = Session::new();
    s.prefs.user_name = "Lee".into();
    s.execute("branch.create", &json!({"name":"Draft"})).unwrap();
    s.execute("branch.requestReview", &json!({"reviewer":"Lee"})).unwrap();
    let mut ui = Ui::new(s);
    ui.app.ui.versions.open = true;
    ui.frames(2, Vec::new);
    assert!(find_text(&ui.frame_output(vec![]), "Awaiting your review").is_some());
    ui.run("branch.approve", json!({}));
    assert!(find_text(&ui.frame_output(vec![]), "Awaiting your review").is_none());
}

#[test]
fn a_review_invitation_waiting_behind_a_preview_is_said_when_it_ends() {
    use crate::live_tests::Harness;
    use crate::online_tests::toast;
    use figcraft_doc::branch_review::{BranchReview, Decision};
    use figcraft_engine::figcraft_collab::{BranchEvent, BranchStatus, ServerMsg, SharedBranch};
    use figcraft_engine::live::Event::Sync;
    let (mut h, _) = Harness::new();
    h.joined();
    h.sync();
    let event = |e| Sync(ServerMsg::Branch(Box::new(e)));
    let branch = SharedBranch {
        id: "draft".into(),
        name: "Draft".into(),
        client: 1,
        rev: 1,
        time: 1,
        status: BranchStatus::Active,
        base_diff: vec![],
        head_diff: vec![],
    };
    h.send(vec![event(BranchEvent::ReviewsReady), Sync(ServerMsg::Branches(vec![branch]))]);
    h.frames(2);
    h.app.run("branch.open", json!({"id":"draft"})).unwrap();
    h.app.run("file.saveVersion", json!({"name":"First"})).unwrap();
    h.app.run("version.preview", json!({"index":0})).unwrap();
    h.frames(2);
    // Hana asks Ada for a review while the branch's tab shows a version: it waits for the tab.
    let reviewers = [("Ada Lovelace".into(), BranchReview { decision: Decision::Requested, note: String::new() })].into();
    h.send(vec![event(BranchEvent::Reviews { id: "draft".into(), reviewers })]);
    h.frames(2);
    assert!(!toast(&h).contains("asked to review"), "not yet: {}", toast(&h));
    // The preview ends, and nothing more comes from the network.
    h.app.run("version.exitPreview", json!({}));
    h.frames(2);
    assert!(toast(&h).contains("asked to review"), "{}", toast(&h));
}

#[test]
fn pending_branch_merge_keeps_conflict_choice_after_refusal() {
    use crate::live_tests::{Harness, has_text, text_center};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    use figcraft_engine::figcraft_collab::{BranchEvent, BranchStatus, Change, Json, Prop, ServerMsg, SharedBranch};
    use figcraft_engine::live::Event::Sync;
    let (mut h, rect) = Harness::new();
    h.joined();
    h.sync();
    let rename = |name: &str| vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of(name).unwrap() }];
    let event = |e| Sync(ServerMsg::Branch(Box::new(e)));
    h.send(vec![
        event(BranchEvent::ReviewsReady),
        Sync(ServerMsg::Branches(vec![SharedBranch {
            id: "draft".into(),
            name: "Draft".into(),
            client: 1,
            rev: 1,
            time: 1,
            status: BranchStatus::Active,
            base_diff: rename("Base"),
            head_diff: rename("Branch name"),
        }])),
    ]);
    h.frames(2);
    crate::branch_ui::open(&mut h.app, Some("draft"));
    let key = format!("{rect}/name");
    h.app.ui.branch_review.as_mut().unwrap().picks.insert(key.clone(), Side::Branch);
    let shapes = h.frames(2);
    h.click(text_center(&shapes, "Merge into main"));
    assert!(has_text(&h.frames(2), "Waiting for merge confirmation"));
    h.send(vec![
        event(BranchEvent::Reviews {
            id: "draft".into(),
            reviewers: [("Hana".into(), BranchReview { decision: Decision::ChangesRequested, note: "Rework".into() })].into(),
        }),
        Sync(ServerMsg::Reject { batch_id: 1, reason: "changes have been requested".into(), fixes: vec![] }),
    ]);
    assert!(has_text(&h.frames(2), "Merge anyway"));
    assert_eq!(h.app.ui.branch_review.as_ref().unwrap().picks.get(&key), Some(&Side::Branch));
}
