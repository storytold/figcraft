//! Session restore: a saved session survives the preferences file (and junk in it never costs the
//! other preferences, nor a panic); `session.restore` opens the tabs again in their order with
//! their page and view and the one in front, skips files that are gone and says which, joins
//! your online files again through their records (a scripted link) and puts each in its place
//! when it arrives, or, when its server can't be reached, comes back as a tab in its place that
//! joins it with Try again; windows keep their own tabs; the last run's session on offer is restored
//! once; junk parameters are refused or ignored.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{Admin, AdminReply, ClientMsg, HostInfo};
use serde_json::{Value, json};

use crate::live::{Access, Event, HostOptions, LiveLink, Presence, PublishOptions, Role, SessionInfo, Shared, Status};
use crate::restore::{Arrival, MAX_TABS, MAX_WINDOWS, SavedGroup, SavedPlace, SavedSession, SavedTab, SavedWindow};
use crate::{Prefs, Session};

const SERVER: &str = "wss://share.example/";

/// A folder of saved files named `names`, and their paths.
fn files(test: &str, names: &[&str]) -> (std::path::PathBuf, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("figcraft-restore-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::empty();
    let paths = names
        .iter()
        .map(|n| {
            let path = dir.join(format!("{n}.figcraft")).to_string_lossy().into_owned();
            s.execute("file.new", &json!({"name": n})).unwrap();
            s.execute("page.add", &json!({"name": "Second"})).unwrap();
            s.execute("page.select", &json!({"index": 0})).unwrap();
            s.execute("file.saveAs", &json!({"path": path})).unwrap();
            path
        })
        .collect();
    (dir, paths)
}

fn tab(path: &str) -> SavedTab {
    SavedTab { path: Some(path.into()), ..SavedTab::default() }
}

fn window(tabs: Vec<SavedTab>, front: usize) -> SavedWindow {
    SavedWindow { tabs, front, ..SavedWindow::default() }
}

fn names(s: &Session) -> Vec<String> {
    s.docs.iter().map(|d| d.doc.name.clone()).collect()
}

/// A session with `saved` kept in its preferences, as a new run has it.
fn run_with(saved: SavedSession) -> Session {
    let mut s = Session::empty();
    s.prefs.session = saved;
    s.prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
    s
}

#[test]
fn a_saved_session_survives_the_preferences_file() {
    let saved = SavedSession {
        windows: vec![
            SavedWindow {
                rect: Some([10.0, 20.0, 1200.0, 800.0]),
                maximized: true,
                fullscreen: false,
                monitor: Some([0.0, 0.0, 1920.0, 1080.0]),
                scale: Some(2.0),
                tabs: vec![
                    SavedTab {
                        path: Some("C:/work/a.figcraft".into()),
                        page: 2,
                        view: Some([10.5, -4.0, 2.0]),
                        group: Some(0),
                        ..SavedTab::default()
                    },
                    SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), ..SavedTab::default() },
                ],
                front: 1,
                left_tab: "assets".into(),
                right_tab: "inspect".into(),
                left_collapsed: true,
                panel_widths: Some([300.0, 280.0]),
                groups: vec![SavedGroup { name: "Work".into(), color: "red".into(), folded: true }],
                agent_window: Some(SavedPlace {
                    rect: Some([2000.0, 40.0, 420.0, 720.0]),
                    maximized: false,
                    monitor: Some([1920.0, 0.0, 1920.0, 1080.0]),
                    scale: Some(1.5),
                    size: Some([420.0, 720.0]),
                }),
            },
            window(vec![tab("/home/me/b.figcraft")], 0),
        ],
    };
    let s = run_with(saved.clone());
    assert_eq!(s.prefs.session, saved);
    assert_eq!(s.prefs.session.tabs(), 3);
    // No token is ever in it.
    assert!(!serde_json::to_string(&s.prefs.session).unwrap().contains("owner"));
}

#[test]
fn junk_in_a_saved_session_never_panics_or_costs_the_other_preferences() {
    let deep = (0..200).fold(json!(1), |v, _| json!([v]));
    let junk = [
        json!(null),
        json!(7),
        json!("windows"),
        json!([]),
        json!({"windows": 3}),
        json!({"windows": {"0": {}}}),
        json!({"windows": [null, 1, "w", [], {"tabs": "none"}, {"tabs": [null, 2, {}, {"path": 5}, {"path": ""}, {"file": "f"}, {"server": "http://x/", "file": "f"}]}]}),
        json!({"windows": [{"rect": [0, 0, 0, 0], "tabs": [{"path": "a"}]}, {"rect": [1e30, 0, 800, 600]}, {"rect": ["a", null, {}, []]}, {"rect": [0, 0, 1e9, 1e9]}, {"rect": [0, 0, 800]}]}),
        json!({"windows": [{"front": -4, "maximized": "yes", "fullscreen": 1, "leftTab": 9, "rightTab": "x".repeat(5000), "panelWidths": [1e300, -1e300], "tabs": [{"path": "a", "page": -1, "view": [0, 0]}, {"path": "b", "page": 1e99, "view": [1e308, -1e308, 0]}]}]}),
        json!({"windows": [{"tabs": [{"path": "a\u{0}b"}, {"path": "p".repeat(100_000)}, {"server": "wss://x/", "file": "bad id"}, {"server": "wss://x/", "file": "i".repeat(65)}]}]}),
        json!({"windows": deep}),
        json!({"windows": [{"scale": 0}, {"scale": -2}, {"scale": "2"}, {"scale": 1e9}, {"scale": 1e-9}, {"scale": null}]}),
        json!({"windows": [{"agentWindow": {"size": [0, 0]}}, {"agentWindow": {"size": [1e9, 500]}}, {"agentWindow": {"size": "big"}}, {"agentWindow": {"size": [420]}}]}),
    ];
    for j in &junk {
        let read = SavedSession::read(j);
        assert!(read.windows.len() <= MAX_WINDOWS);
        for w in &read.windows {
            let size = w.agent_window.and_then(|a| a.size);
            assert!(size.is_none_or(|s| s.iter().all(|n| (100.0..=16_384.0).contains(n))), "a size no window has: {j}");
            assert!(w.tabs.is_empty() || w.front < w.tabs.len(), "{j}");
            assert!(w.rect.is_none_or(|r| r.iter().all(|n| n.is_finite()) && r[2] >= 100.0 && r[3] >= 100.0 && r[2] <= 16_384.0), "{j}");
            assert!(w.scale.is_none(), "a scale no screen has: {j}");
            for t in &w.tabs {
                assert!(t.path.is_some() || (t.server.is_some() && t.file.is_some()), "{j}");
                assert!(t.view.is_none_or(|v| v.iter().all(|n| n.is_finite()) && v[2] > 0.0), "{j}");
            }
        }
        // The other preferences load whatever the session is.
        let prefs: Prefs = serde_json::from_value(json!({"theme": "dark", "session": j, "start_on_home": true})).unwrap();
        assert_eq!((prefs.theme.as_str(), prefs.start_on_home, &prefs.session), ("dark", true, &read));
    }
    // Zero-sized and absurd rectangles are dropped, their windows kept.
    let read = SavedSession::read(&junk[7]);
    assert_eq!(read.windows.len(), 5);
    assert!(read.windows.iter().all(|w| w.rect.is_none()));
    // Unusable tabs are skipped; the tab in front keeps its place among the ones kept.
    let read = SavedSession::read(&json!({"windows": [{"front": 3, "tabs": [{"path": "a"}, {}, {"path": "a"}, {"path": "b"}, {"path": "c"}]}]}));
    assert_eq!((read.windows[0].tabs.len(), read.windows[0].front), (3, 1));
    // Huge lists are cut to the limits.
    let many: Vec<Value> = (0..600).map(|i| json!({"path": format!("f{i}")})).collect();
    let windows: Vec<Value> = (0..200).map(|_| json!({"tabs": many})).collect();
    let read = SavedSession::read(&json!({"windows": windows}));
    assert_eq!((read.windows.len(), read.windows[0].tabs.len()), (MAX_WINDOWS, MAX_TABS));
    // A preferences file cut off anywhere is an error to read, never a panic.
    let whole = serde_json::to_string(&json!({"prefs": run_with(read).prefs})).unwrap();
    for cut in (0..whole.len().min(4000)).step_by(7).filter(|c| whole.is_char_boundary(*c)) {
        let _ = serde_json::from_str::<Value>(&whole[..cut]).map(|v| serde_json::from_value::<Prefs>(v["prefs"].clone()));
    }
}

#[test]
fn tabs_come_back_in_order_with_their_page_view_and_the_one_in_front() {
    let (dir, paths) = files("order", &["A", "B", "C"]);
    let saved = SavedSession {
        windows: vec![window(vec![tab(&paths[2]), SavedTab { page: 1, view: Some([40.0, -30.0, 3.0]), ..tab(&paths[0]) }, tab(&paths[1])], 1)],
    };
    let mut s = run_with(saved);
    let r = s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(r, json!({"windows": 1, "opened": 3, "joining": 0, "unreachable": [], "missing": []}));
    assert_eq!(names(&s), ["C", "A", "B"]);
    let front = s.ds().unwrap();
    assert_eq!(front.doc.name, "A", "the tab in front");
    assert_eq!(front.doc.pages.iter().position(|p| *p == front.page), Some(1), "its page");
    assert_eq!((front.view.cx, front.view.cy, front.view.zoom), (40.0, -30.0, 3.0), "its view");
    assert!(!front.is_dirty());
    // What the interface places: the window with its documents and the one in front.
    let (placed, missing) = s.restore.placing.take().unwrap();
    assert_eq!((placed.len(), missing), (1, 0));
    assert_eq!(placed[0].docs, s.docs.iter().map(|d| d.uid).collect::<Vec<_>>());
    assert_eq!(placed[0].front, Some(s.docs[1].uid));
    assert!(s.ui_requests.iter().any(|u| u.kind == "session.restore"));
    // The open tabs as a saved session again.
    let tabs: Vec<SavedTab> = s.docs.iter().filter_map(|d| s.saved_tab(d)).collect();
    assert_eq!(tabs.iter().map(|t| t.path.clone().unwrap()).collect::<Vec<_>>(), [paths[2].clone(), paths[0].clone(), paths[1].clone()]);
    assert_eq!((tabs[1].page, tabs[1].view), (1, Some([40.0, -30.0, 3.0])));
    // Restoring again opens nothing twice; files open already are put in order.
    s.execute("doc.switch", &json!({"index": 2})).unwrap();
    let again = json!({"windows": [{"tabs": [{"path": paths[1]}, {"path": paths[0]}], "front": 0}]});
    let r = s.execute("session.restore", &json!({"session": again})).unwrap();
    assert_eq!((&r["opened"], names(&s)), (&json!(0), vec!["B".to_string(), "A".into(), "C".into()]));
    assert_eq!(s.ds().unwrap().doc.name, "B");
    // A document that was never saved isn't a tab of a saved session.
    s.execute("file.new", &json!({})).unwrap();
    assert_eq!(s.saved_tab(s.ds().unwrap()), None);
    let _ = std::fs::remove_dir_all(dir);
}

/// Tab groups come back with their name, colour and fold, around the same tabs; a group whose
/// files are all gone is gone too, and a tab naming a group that isn't there joins none.
#[test]
fn tab_groups_come_back_after_a_restart() {
    let (dir, paths) = files("groups", &["A", "B", "C", "D"]);
    let mut s = Session::empty();
    for p in &paths {
        s.execute("file.open", &json!({"path": p})).unwrap();
    }
    s.execute("tabGroup.create", &json!({"tabs": [1, 3], "name": "Review", "color": "purple", "folded": true})).unwrap();
    let open: Vec<(u64, SavedTab)> = s.docs.iter().filter_map(|d| Some((d.uid, s.saved_tab(d)?))).collect();
    let (mut tabs, _, groups) = s.saved_window_tabs(open, None, |k| k == 0);
    assert_eq!(groups, [SavedGroup { name: "Review".into(), color: "purple".into(), folded: true }]);
    assert_eq!(tabs.iter().map(|t| t.group).collect::<Vec<_>>(), [None, Some(0), Some(0), None]);
    tabs[0].group = Some(7);
    let gone = SavedGroup { name: "Gone".into(), ..groups[0].clone() };
    tabs.push(SavedTab { group: Some(1), ..tab(&dir.join("gone.figcraft").to_string_lossy()) });
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups: vec![groups[0].clone(), gone], ..SavedWindow::default() }] });
    s.execute("session.restore", &json!({})).unwrap();
    let r = s.execute("tabGroup.list", &json!({})).unwrap();
    assert_eq!(r["groups"].as_array().map(Vec::len), Some(1));
    let g = &r["groups"][0];
    assert_eq!((g["name"].as_str(), g["color"].as_str(), g["folded"].as_bool()), (Some("Review"), Some("purple"), Some(true)));
    let grouped: Vec<String> = g["tabs"].as_array().unwrap().iter().map(|i| s.docs[i.as_u64().unwrap() as usize].doc.name.clone()).collect();
    assert_eq!(grouped, ["B", "D"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn files_that_are_gone_are_skipped_and_named() {
    let (dir, paths) = files("missing", &["A", "B", "C"]);
    std::fs::remove_file(&paths[0]).unwrap();
    std::fs::write(&paths[2], b"not a file of ours").unwrap();
    let saved = SavedSession { windows: vec![window(paths.iter().map(|p| tab(p)).collect(), 0)] };
    let mut s = run_with(saved);
    let r = s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(r, json!({"windows": 1, "opened": 1, "joining": 0, "unreachable": [], "missing": ["A.figcraft", "C.figcraft"]}));
    assert_eq!(names(&s), ["B"]);
    assert_eq!(s.restore.placing.as_ref().map(|p| p.1), Some(2), "the interface says how many");
    // The tab in front was gone: the first one that opened shows.
    assert_eq!(s.ds().unwrap().doc.name, "B");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn windows_keep_their_own_tabs() {
    let (dir, paths) = files("windows", &["A", "B", "C"]);
    let saved = SavedSession {
        windows: vec![
            SavedWindow { rect: Some([0.0, 0.0, 1000.0, 700.0]), ..window(vec![tab(&paths[0])], 0) },
            // (A file listed in two windows is a tab of the first.)
            SavedWindow {
                rect: Some([200.0, 100.0, 900.0, 600.0]),
                maximized: true,
                ..window(vec![tab(&paths[1]), tab(&paths[2]), tab(&paths[0])], 1)
            },
        ],
    };
    let mut s = run_with(saved.clone());
    let r = s.execute("session.restore", &json!({})).unwrap();
    assert_eq!((&r["windows"], &r["opened"]), (&json!(2), &json!(3)));
    let (placed, _) = s.restore.placing.take().unwrap();
    let uid = |n: &str| s.docs.iter().find(|d| d.doc.name == n).unwrap().uid;
    assert_eq!((placed[0].docs.clone(), placed[0].front), (vec![uid("A")], Some(uid("A"))));
    assert_eq!((placed[1].docs.clone(), placed[1].front), (vec![uid("B"), uid("C")], Some(uid("C"))));
    assert_eq!(placed[1].saved, saved.windows[1]);
    assert_eq!(s.ds().unwrap().doc.name, "A", "the main window's tab in front is the session's");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_last_runs_session_on_offer_is_restored_once() {
    let (dir, paths) = files("offer", &["A", "B"]);
    // This run started without restoring: its own session is what the preferences hold now.
    let mut s = run_with(SavedSession { windows: vec![window(vec![tab(&paths[1])], 0)] });
    s.restore.last = Some(SavedSession { windows: vec![window(vec![tab(&paths[0])], 0)] });
    s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(names(&s), ["A"]);
    assert!(s.restore.last.is_none());
    s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(names(&s), ["B", "A"], "then the one kept with the preferences");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn junk_parameters_are_refused_or_ignored() {
    let (dir, paths) = files("sweep", &["A"]);
    let mut s = run_with(SavedSession { windows: vec![window(vec![tab(&paths[0])], 0)] });
    for j in [json!(7), json!("all"), json!([1, 2]), json!(true)] {
        assert!(s.execute("session.restore", &json!({"session": j})).unwrap_err().to_string().contains("saved session"));
    }
    assert!(s.docs.is_empty() && s.restore.placing.is_none());
    for j in [json!({}), json!({"windows": 5}), json!({"windows": [{"tabs": [{"path": 3}, {"path": "no/such/file.figcraft"}]}]})] {
        let r = s.execute("session.restore", &json!({"session": j})).unwrap();
        assert_eq!(r["opened"], 0, "{j}");
    }
    assert!(s.docs.is_empty());
    // Nothing saved: nothing to do, and nothing asked of the interface.
    let mut empty = Session::empty();
    assert_eq!(
        empty.execute("session.restore", &json!(null)).unwrap(),
        json!({"windows": 0, "opened": 0, "joining": 0, "unreachable": [], "missing": []})
    );
    assert!(empty.ui_requests.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// What the scripted server was asked to join and the events its link hands out next.
#[derive(Default)]
struct Script {
    joined: Vec<(u64, String)>,
    events: Vec<(u64, Event)>,
    /// The server refuses every connection at once, with this.
    refuse: Option<String>,
}

struct Link(Arc<Mutex<Script>>);

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("not in this test".into())
    }
    fn join(&mut self, session: u64, link: &str, _: &str) -> Result<(), String> {
        let mut script = self.0.lock().unwrap();
        if let Some(why) = &script.refuse {
            return Err(why.clone());
        }
        script.joined.push((session, link.to_string()));
        Ok(())
    }
    fn publish(&mut self, _: u64, _: PublishOptions) -> Result<(), String> {
        Err("not in this test".into())
    }
    fn hosting(&mut self, _: &str, _: &str, _: &str, _: Option<Admin>) -> Result<(HostInfo, Option<AdminReply>), String> {
        Err("not in this test".into())
    }
    fn share(&mut self, _: &str, _: &str, _: &str, _: &[String], _: bool, _: Option<u64>) -> Result<Option<Shared>, String> {
        Err("not in this test".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        std::mem::take(&mut self.0.lock().unwrap().events)
    }
}

fn edit_link(file: &str) -> String {
    format!("figcraft://join?server={SERVER}&file={file}&token=EditSecretEditSecret00")
}

/// The record of online file `file`, as the preferences file holds it.
fn record(file: &str) -> Value {
    json!({"server": SERVER, "file": file, "name": format!("Online {file}"), "owner": "OwnerSecretOwnerSecret", "edit": edit_link(file), "view": "", "created": 1, "opened": 1})
}

/// The file of session `session` arrives from the scripted server.
fn arrive(script: &Arc<Mutex<Script>>, session: u64, file: &str) {
    let info = SessionInfo {
        role: Role::Guest,
        me: 1,
        name: "Me".into(),
        color: "#0D99FF".into(),
        file_name: format!("Online {file}"),
        pages: vec![],
        link: edit_link(file),
        url: String::new(),
        address: SERVER.into(),
        network: true,
        access: Access::Edit,
        view: None,
        comment: None,
    };
    // Two pages: a tab comes back on the second.
    let mut file = Session::new();
    file.execute("page.add", &json!({"name": "Second"})).unwrap();
    let (_, _, sync) = crate::live_tests::serve(&file.doc().unwrap().clone());
    script.lock().unwrap().events.extend([(session, Event::Welcome { info, peers: vec![] }), (session, sync)]);
}

#[test]
fn online_files_are_joined_again_and_take_their_place_when_they_arrive() {
    let (dir, paths) = files("online", &["A", "B"]);
    let online =
        |file: &str| SavedTab { server: Some(SERVER.into()), file: Some(file.into()), page: 0, view: Some([5.0, 6.0, 1.5]), ..SavedTab::default() };
    let saved =
        SavedSession { windows: vec![window(vec![tab(&paths[0]), online("f1"), tab(&paths[1])], 1), window(vec![online("f2"), online("gone")], 0)] };
    let mut s = run_with(saved);
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1"), record("f2")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    let r = s.execute("session.restore", &json!({})).unwrap();
    // The one no longer recorded on this computer counts as gone.
    assert_eq!(r, json!({"windows": 2, "opened": 2, "joining": 2, "unreachable": [], "missing": ["gone"]}));
    assert!(!r.to_string().contains("Secret"));
    let joined = script.lock().unwrap().joined.clone();
    assert_eq!(joined.iter().map(|j| j.1.clone()).collect::<Vec<_>>(), [edit_link("f1"), edit_link("f2")], "as their owner, with the recorded links");
    assert_eq!(names(&s), ["A", "B"]);
    // Until they arrive they are still tabs of their windows.
    let waiting: Vec<(usize, Option<String>)> = s.restore.joining().map(|(k, t)| (k, t.file.clone())).collect();
    assert_eq!(waiting, [(0, Some("f1".into())), (1, Some("f2".into()))]);
    assert!(s.restore_arrivals().is_empty());
    // A session saved meanwhile keeps f1 between A and B, and in front of its window, though A shows.
    let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
    let (tabs, front) = s.restore.with_joining(open, |k| k == 0);
    assert_eq!(tabs.iter().map(|t| t.file.is_some()).collect::<Vec<_>>(), [false, true, false]);
    assert_eq!(front, Some(1), "the tab in front is the one on its way");

    // The first arrives: between A and B, in front of its window, with its view.
    arrive(&script, joined[0].0, "f1");
    s.live_poll();
    let arrived = s.restore_arrivals();
    let uid = s.docs.iter().find(|d| d.path.is_none()).unwrap().uid;
    assert_eq!(arrived, [Arrival { uid, window: 0, front: true, replaces: None }]);
    assert_eq!(s.docs.iter().map(|d| d.path.is_some()).collect::<Vec<_>>(), [true, false, true]);
    let ds = s.docs.iter().find(|d| d.uid == uid).unwrap();
    assert_eq!((ds.view.cx, ds.view.cy, ds.view.zoom), (5.0, 6.0, 1.5));
    assert_eq!(s.saved_tab(ds).map(|t| (t.server, t.file)), Some((Some(SERVER.into()), Some("f1".into()))), "a tab of the next saved session");
    assert_eq!(s.restore.joining().count(), 1);

    // The other's server can't be reached: it comes back as a tab of its window all the same, in
    // front there, saying why.
    script.lock().unwrap().events.push((joined[1].0, Event::Status(Status::Failed { reason: "no answer from the server (timed out)".into() })));
    s.live_poll();
    let arrived = s.restore_arrivals();
    let tab = s.docs.iter().find(|d| d.doc.name == "Online f2").unwrap().uid;
    assert_eq!(arrived, [Arrival { uid: tab, window: 1, front: true, replaces: None }]);
    assert_eq!(s.restore.joining().count(), 0);
    let u = s.restore.unreachable(tab).unwrap();
    assert_eq!((u.name.as_str(), u.reason.as_str()), ("Online f2", "no answer from the server (timed out)"));
    assert_eq!(s.docs.len(), 4);
    assert!(s.live.get(joined[1].0).is_none(), "the failed join is over: the tab tries again");
    let _ = std::fs::remove_dir_all(dir);
}

/// A session saved while grouped online files are still on their way keeps them in their groups,
/// even a group none of whose tabs is open yet.
#[test]
fn online_files_on_their_way_keep_their_tab_groups_in_a_session_saved_meanwhile() {
    let (dir, paths) = files("groups-online", &["A", "B"]);
    let online =
        |file: &str, group: usize| SavedTab { server: Some(SERVER.into()), file: Some(file.into()), group: Some(group), ..SavedTab::default() };
    let groups = vec![
        SavedGroup { name: "Mixed".into(), color: "red".into(), folded: false },
        SavedGroup { name: "Online".into(), color: "blue".into(), folded: true },
    ];
    let tabs = vec![SavedTab { group: Some(0), ..tab(&paths[0]) }, online("f1", 0), online("f2", 1), online("f3", 1), tab(&paths[1])];
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups: groups.clone(), ..SavedWindow::default() }] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1"), record("f2"), record("f3")]})).unwrap().online_files;
    s.live.install(Box::new(Link(Arc::new(Mutex::new(Script::default())))));
    s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(s.restore.joining().count(), 3, "still on their way");
    let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
    let (tabs, _, saved) = s.saved_window_tabs(open, None, |k| k == 0);
    assert_eq!(saved, groups);
    assert_eq!(tabs.iter().map(|t| t.group).collect::<Vec<_>>(), [Some(0), Some(0), Some(1), Some(1), None]);
    let _ = std::fs::remove_dir_all(dir);
}

/// A group ungrouped while one of its files is still reconnecting stays ungrouped: in a session
/// saved meanwhile, and when that file arrives.
#[test]
fn an_ungrouped_group_stays_gone_while_its_files_reconnect() {
    let (dir, paths) = files("groups-ungrouped", &["A"]);
    let online = SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), group: Some(0), ..SavedTab::default() };
    let tabs = vec![SavedTab { group: Some(0), ..tab(&paths[0]) }, online];
    let groups = vec![SavedGroup { name: "Work".into(), color: "red".into(), folded: false }];
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups, ..SavedWindow::default() }] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let id = s.tab_groups.list[0].id;
    s.execute("tabGroup.ungroup", &json!({"group": id})).unwrap();
    let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
    let (tabs, _, saved) = s.saved_window_tabs(open, None, |k| k == 0);
    assert!(saved.is_empty(), "no group saved: {saved:?}");
    assert!(tabs.iter().all(|t| t.group.is_none()));
    let joined = script.lock().unwrap().joined.clone();
    arrive(&script, joined[0].0, "f1");
    s.live_poll();
    assert_eq!(s.restore_arrivals().len(), 1, "the file arrived");
    assert!(s.tab_groups.list.is_empty(), "and the group didn't come back with it");
    let _ = std::fs::remove_dir_all(dir);
}

/// A batch that ungroups a group and then fails puts the group back for its files still
/// reconnecting too: one arriving afterwards joins it.
#[test]
fn a_failed_batch_that_ungrouped_keeps_reconnecting_files_in_the_group() {
    let (dir, paths) = files("groups-batch", &["A"]);
    let online = SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), group: Some(0), ..SavedTab::default() };
    let tabs = vec![SavedTab { group: Some(0), ..tab(&paths[0]) }, online];
    let groups = vec![SavedGroup { name: "Work".into(), color: "red".into(), folded: false }];
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups: groups.clone(), ..SavedWindow::default() }] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let id = s.tab_groups.list[0].id;
    let r = s.execute(
        "command.batch",
        &json!({"commands": [
            {"command": "tabGroup.ungroup", "params": {"group": id}},
            {"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}}
        ]}),
    );
    assert!(r.is_err());
    let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
    let (tabs, _, saved) = s.saved_window_tabs(open, None, |k| k == 0);
    assert_eq!(saved, groups, "a session saved meanwhile keeps the group");
    assert_eq!(tabs.iter().map(|t| t.group).collect::<Vec<_>>(), [Some(0), Some(0)]);
    let joined = script.lock().unwrap().joined.clone();
    arrive(&script, joined[0].0, "f1");
    s.live_poll();
    let arrived = s.restore_arrivals();
    assert_eq!(arrived.len(), 1);
    assert_eq!(s.tab_groups.of(arrived[0].uid).map(|g| g.id), Some(id), "the file arrives in its group");
    let _ = std::fs::remove_dir_all(dir);
}

/// An ungrouped file arriving after a tab that was grouped with the next one meanwhile doesn't
/// split that group.
#[test]
fn an_ungrouped_file_arriving_inside_a_new_group_leaves_it_whole() {
    let (dir, paths) = files("groups-split", &["A", "B"]);
    let online = SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), ..SavedTab::default() };
    let mut s = run_with(SavedSession { windows: vec![window(vec![tab(&paths[0]), online, tab(&paths[1])], 0)] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let id = s.execute("tabGroup.create", &json!({"tabs": [0, 1]})).unwrap()["id"].as_u64().unwrap();
    let joined = script.lock().unwrap().joined.clone();
    arrive(&script, joined[0].0, "f1");
    s.live_poll();
    let arrived = s.restore_arrivals();
    assert_eq!(arrived.len(), 1);
    assert!(s.tab_groups.of(arrived[0].uid).is_none(), "it stays ungrouped");
    let places: Vec<usize> = s.docs.iter().enumerate().filter(|(_, d)| s.tab_groups.of(d.uid).is_some_and(|g| g.id == id)).map(|(i, _)| i).collect();
    assert_eq!(places.len(), 2);
    assert_eq!(places[1], places[0] + 1, "the group's tabs stay side by side: {:?}", names(&s));
    let _ = std::fs::remove_dir_all(dir);
}

/// A group renamed while one of its files reconnects keeps the new name: in a session saved
/// meanwhile, and when that file makes it again after its open tabs closed.
#[test]
fn a_group_renamed_while_its_files_reconnect_comes_back_renamed() {
    let (dir, paths) = files("groups-renamed", &["A"]);
    let online = SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), group: Some(0), ..SavedTab::default() };
    let tabs = vec![SavedTab { group: Some(0), ..tab(&paths[0]) }, online];
    let groups = vec![SavedGroup { name: "Work".into(), color: "red".into(), folded: false }];
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups, ..SavedWindow::default() }] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let id = s.tab_groups.list[0].id;
    s.execute("tabGroup.set", &json!({"group": id, "name": "Renamed", "color": "green", "folded": true})).unwrap();
    let a = s.docs.iter().position(|d| d.path.is_some()).unwrap();
    s.execute("file.close", &json!({"index": a, "force": true})).unwrap();
    let renamed = SavedGroup { name: "Renamed".into(), color: "green".into(), folded: true };
    let open = s.docs.iter().filter_map(|d| Some((d.uid, s.saved_tab(d)?))).collect();
    let (_, _, saved) = s.saved_window_tabs(open, None, |k| k == 0);
    assert_eq!(saved, [renamed], "a session saved meanwhile");
    let joined = script.lock().unwrap().joined.clone();
    arrive(&script, joined[0].0, "f1");
    s.live_poll();
    let arrived = s.restore_arrivals();
    let g = s.tab_groups.of(arrived[0].uid).expect("the file makes its group again");
    assert_eq!((g.name.as_str(), g.color, g.folded), ("Renamed", "green", true));
    let _ = std::fs::remove_dir_all(dir);
}

/// A malformed saved group is skipped without shifting the groups after it onto other tabs.
#[test]
fn a_malformed_saved_group_leaves_the_others_on_their_tabs() {
    let saved: SavedSession = serde_json::from_value(json!({"windows": [{
        "tabs": [{"path": "/work/a.figcraft", "group": 0}, {"path": "/work/b.figcraft", "group": 1}],
        "groups": ["junk", {"name": "Good", "color": "blue", "folded": false}]
    }]}))
    .unwrap();
    let w = &saved.windows[0];
    assert_eq!(w.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["Good"]);
    assert_eq!(w.tabs.iter().map(|t| t.group).collect::<Vec<_>>(), [None, Some(0)]);
}

/// What `s` would save of its tabs: each one's file name, or its online file's id.
fn saved(s: &Session) -> Vec<String> {
    s.docs
        .iter()
        .filter_map(|d| s.saved_tab(d))
        .map(|t| t.file.or(t.path.map(|p| p.rsplit(['/', '\\']).next().unwrap().to_string())).unwrap())
        .collect()
}

/// The server refuses the last connection asked of it.
fn refuse(script: &Arc<Mutex<Script>>) {
    let session = script.lock().unwrap().joined.last().unwrap().0;
    script.lock().unwrap().events.push((session, Event::Status(Status::Failed { reason: "the server refused the connection".into() })));
}

/// The online file f1, left between the saved files A and B, in front, on its second page.
fn f1_between() -> SavedTab {
    SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), page: 1, view: Some([5.0, 6.0, 1.5]), ..SavedTab::default() }
}

/// A run restoring A, f1 and B whose server refuses f1's connection: the folder, the session, the
/// scripted server and f1's tab.
fn refused_restore(test: &str) -> (std::path::PathBuf, Session, Arc<Mutex<Script>>, u64) {
    let (dir, paths) = files(test, &["A", "B"]);
    let mut s = run_with(SavedSession { windows: vec![window(vec![tab(&paths[0]), f1_between(), tab(&paths[1])], 1)] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    refuse(&script);
    s.live_poll();
    let arrived = s.restore_arrivals();
    let tab = s.docs[1].uid;
    assert_eq!(arrived, [Arrival { uid: tab, window: 0, front: true, replaces: None }]);
    (dir, s, script, tab)
}

#[test]
fn an_online_tab_whose_server_refuses_comes_back_in_its_place() {
    // The file comes back as a tab between A and B, in front, named after it, and the next saved
    // session keeps it there.
    let (dir, mut s, script, tab) = refused_restore("refused");
    assert_eq!(names(&s), ["A", "Online f1", "B"]);
    assert_eq!(saved(&s), ["A.figcraft", "f1", "B.figcraft"]);
    assert_eq!(s.saved_tab(&s.docs[1]), Some(f1_between()), "with its saved page and view");
    assert_eq!(s.restore.unreachable(tab).map(|u| u.reason.as_str()), Some("the server refused the connection"));
    // Its tab is empty and can't be edited.
    s.active = 1;
    assert!(s.execute("page.add", &json!({"name": "Mine"})).is_err());
    assert_eq!(s.ds().unwrap().doc.pages.len(), 1);
    assert!(!s.ds().unwrap().is_dirty());

    // Try again while the server is still down: the record's link again, and the tab says why.
    let r = s.execute("session.retry", &json!({})).unwrap();
    assert_eq!(r["status"], "connecting");
    assert!(!r.to_string().contains("Secret"));
    assert!(s.restore.retrying());
    refuse(&script);
    s.live_poll();
    assert!(s.restore_arrivals().is_empty());
    assert!(!s.restore.retrying());
    assert_eq!(s.restore.unreachable(tab).map(|u| u.reason.as_str()), Some("the server refused the connection"));
    assert_eq!(names(&s), ["A", "Online f1", "B"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn try_again_joins_an_unreachable_online_tab_once_the_server_is_up() {
    let (dir, mut s, script, tab) = refused_restore("refused-retry");
    // The server is up: Try again joins, and the file takes the tab's place on its page and view.
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    s.execute("session.retry", &json!({"index": 1})).unwrap();
    assert_eq!(s.ds().unwrap().uid, tab, "the tab comes to the front");
    let joined = script.lock().unwrap().joined.clone();
    assert_eq!(joined.iter().map(|j| j.1.clone()).collect::<Vec<_>>(), [edit_link("f1"), edit_link("f1")], "from its record each time");
    arrive(&script, joined[1].0, "f1");
    s.live_poll();
    let arrived = s.restore_arrivals();
    let uid = s.docs[1].uid;
    assert_ne!(uid, tab);
    assert_eq!(arrived, [Arrival { uid, window: 0, front: false, replaces: Some(tab) }]);
    assert_eq!(s.docs.iter().map(|d| d.path.is_some()).collect::<Vec<_>>(), [true, false, true], "in the tab's place");
    assert_eq!(s.ds().unwrap().uid, uid, "in front, as its tab was");
    let ds = &s.docs[1];
    assert_eq!(ds.doc.pages.iter().position(|p| *p == ds.page), Some(1), "on its saved page");
    assert_eq!((ds.view.cx, ds.view.cy, ds.view.zoom), (5.0, 6.0, 1.5));
    assert!(s.restore.unreachable(tab).is_none() && s.restore.unreachable(uid).is_none());
    assert_eq!(saved(&s), ["A.figcraft", "f1", "B.figcraft"]);
    assert!(s.execute("session.retry", &json!({"index": 1})).is_err(), "only a tab that couldn't be reached tries again");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_grouped_online_tab_try_again_joins_stays_in_its_group() {
    let (dir, paths) = files("refused-group", &["A", "B"]);
    let tabs = vec![tab(&paths[0]), SavedTab { group: Some(0), ..f1_between() }, SavedTab { group: Some(0), ..tab(&paths[1]) }];
    let groups = vec![SavedGroup { name: "Work".into(), color: "green".into(), folded: false }];
    let mut s = run_with(SavedSession { windows: vec![SavedWindow { tabs, groups, front: 1, ..SavedWindow::default() }] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    refuse(&script);
    s.live_poll();
    s.restore_arrivals();
    let tab = s.docs[1].uid;
    let group = s.tab_groups.of(tab).map(|g| g.id);
    assert!(group.is_some(), "the tab of the file that couldn't be reached is in its group");
    s.execute("session.retry", &json!({"index": 1})).unwrap();
    let joined = script.lock().unwrap().joined.clone();
    arrive(&script, joined[1].0, "f1");
    s.live_poll();
    s.restore_arrivals();
    let uid = s.docs[1].uid;
    assert_ne!(uid, tab);
    assert_eq!(s.tab_groups.of(uid).map(|g| g.id), group, "the file takes its tab's place in the group");
    assert_eq!(s.tab_groups.get(group.unwrap()).map(|g| g.tabs.len()), Some(2));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn closing_an_unreachable_tab_forgets_it_and_calls_off_its_join() {
    let f1 = SavedTab { server: Some(SERVER.into()), file: Some("f1".into()), ..SavedTab::default() };
    let mut s = run_with(SavedSession { windows: vec![window(vec![f1], 0)] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script { refuse: Some("the server refused the connection".into()), ..Script::default() }));
    s.live.install(Box::new(Link(script.clone())));
    // A join refused at once: the tab is there straight away.
    let r = s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(r, json!({"windows": 1, "opened": 0, "joining": 0, "unreachable": ["f1"], "missing": []}));
    assert_eq!(names(&s), ["Online f1"]);
    let tab = s.docs[0].uid;
    assert_eq!(s.restore.unreachable(tab).map(|u| u.reason.as_str()), Some("the server refused the connection"));
    assert!(s.execute("session.retry", &json!({})).is_err(), "still refused");

    // Try again is on its way when the tab closes: the join is called off, and nothing is kept.
    script.lock().unwrap().refuse = None;
    let session = s.execute("session.retry", &json!({})).unwrap()["session"].as_u64().unwrap();
    s.execute("file.close", &json!({"index": 0})).unwrap();
    assert!(s.live.get(session).is_none(), "called off as the tab closes");
    assert_eq!(s.restore.unreachable_tabs().count(), 0);
    // The server answers that join before anything else looks at the restore: the file doesn't open.
    arrive(&script, session, "f1");
    s.live_poll();
    assert!(s.restore_arrivals().is_empty());
    assert!(s.docs.is_empty(), "closing the tab forgot it");
    assert!(saved(&s).is_empty());
}

#[test]
fn a_file_try_again_joins_keeps_the_restored_files_after_it_in_their_places() {
    // A, f1, f2, B: f1's server refuses, and f2 is still on its way when Try again brings f1.
    let (dir, paths) = files("retry-order", &["A", "B"]);
    let online = |file: &str| SavedTab { server: Some(SERVER.into()), file: Some(file.into()), ..SavedTab::default() };
    let mut s = run_with(SavedSession { windows: vec![window(vec![tab(&paths[0]), online("f1"), online("f2"), tab(&paths[1])], 0)] });
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1"), record("f2")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let f2 = script.lock().unwrap().joined[1].0;
    let first = script.lock().unwrap().joined[0].0;
    script.lock().unwrap().events.push((first, Event::Status(Status::Failed { reason: "the server refused the connection".into() })));
    s.live_poll();
    assert_eq!(s.restore_arrivals().len(), 1);
    let name = |t: SavedTab| t.file.or(t.path.map(|p| p.rsplit(['/', '\\']).next().unwrap().to_string())).unwrap();
    // The session saved meanwhile: the open tabs with those on their way in their places.
    let snapshot = |s: &Session| {
        let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
        s.restore.with_joining(open, |k| k == 0).0.into_iter().map(name).collect::<Vec<_>>()
    };
    assert_eq!(snapshot(&s), ["A.figcraft", "f1", "f2", "B.figcraft"]);

    // Try again brings f1 while f2 is still on its way: f2 keeps its place after it.
    let i = s.docs.iter().position(|d| s.restore.unreachable(d.uid).is_some()).unwrap();
    let retry = s.execute("session.retry", &json!({"index": i})).unwrap()["session"].as_u64().unwrap();
    arrive(&script, retry, "f1");
    s.live_poll();
    assert_eq!(s.restore_arrivals().len(), 1);
    assert_eq!(saved(&s), ["A.figcraft", "f1", "B.figcraft"]);
    assert_eq!(snapshot(&s), ["A.figcraft", "f1", "f2", "B.figcraft"], "in a session saved meanwhile");
    arrive(&script, f2, "f2");
    s.live_poll();
    assert_eq!(s.restore_arrivals().len(), 1);
    assert_eq!(saved(&s), ["A.figcraft", "f1", "f2", "B.figcraft"], "where it was left");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn online_files_keep_their_saved_order_whichever_arrives_first_and_in_a_session_saved_meanwhile() {
    let (dir, paths) = files("online-order", &["A"]);
    let online = |file: &str| SavedTab { server: Some(SERVER.into()), file: Some(file.into()), ..SavedTab::default() };
    let saved = SavedSession { windows: vec![window(vec![tab(&paths[0]), online("f1"), online("f2"), online("f3")], 0)] };
    let mut s = run_with(saved);
    s.prefs.online_files = serde_json::from_value::<Prefs>(json!({"online_files": [record("f1"), record("f2"), record("f3")]})).unwrap().online_files;
    let script = Arc::new(Mutex::new(Script::default()));
    s.live.install(Box::new(Link(script.clone())));
    s.execute("session.restore", &json!({})).unwrap();
    let joined = script.lock().unwrap().joined.clone();
    let name = |t: SavedTab| t.file.or(t.path.map(|_| "A".into())).unwrap();
    let file_of = |s: &Session| s.docs.iter().map(|d| name(s.saved_tab(d).unwrap())).collect::<Vec<_>>();
    // The session saved meanwhile: the open tabs with those on their way in their places.
    let snapshot = |s: &Session| {
        let open = s.docs.iter().map(|d| (d.uid, s.saved_tab(d).unwrap())).collect();
        s.restore.with_joining(open, |k| k == 0).0.into_iter().map(name).collect::<Vec<_>>()
    };
    assert_eq!(snapshot(&s), ["A", "f1", "f2", "f3"]);
    // The third arrives, then the second, then the first.
    for (k, file) in [(2, "f3"), (1, "f2"), (0, "f1")] {
        arrive(&script, joined[k].0, file);
        s.live_poll();
        assert_eq!(s.restore_arrivals().len(), 1);
        assert_eq!(snapshot(&s), ["A", "f1", "f2", "f3"], "kept in the saved order after {file} arrived");
    }
    assert_eq!(file_of(&s), ["A", "f1", "f2", "f3"], "the saved order");
    assert_eq!(s.restore.with_joining(vec![], |_| true), (vec![], None), "nothing left on its way");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_branch_tab_comes_back_after_a_restart() {
    let (dir, paths) = files("branch", &["A"]);
    let mut s = Session::empty();
    s.execute("file.open", &json!({"path": paths[0]})).unwrap();
    let id = s.execute("branch.create", &json!({"name": "Try"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("page.select", &json!({"index": 1})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    s.execute("file.save", &json!({})).unwrap();
    let tabs: Vec<SavedTab> = s.docs.iter().filter_map(|d| s.saved_tab(d)).collect();
    assert_eq!(tabs.len(), 2, "the branch tab is kept");
    assert_eq!((tabs[1].path.as_deref(), tabs[1].branch.as_deref(), tabs[1].page), (Some(paths[0].as_str()), Some(id.as_str()), 1));

    // The next run: the file and its branch, in their tabs, the branch in front on its page.
    let mut s = run_with(SavedSession { windows: vec![window(tabs, 1)] });
    let r = s.execute("session.restore", &json!({})).unwrap();
    assert_eq!(r, json!({"windows": 1, "opened": 2, "joining": 0, "unreachable": [], "missing": []}));
    let main = s.docs[0].uid;
    assert_eq!(s.docs.iter().map(|d| d.branch_of.clone()).collect::<Vec<_>>(), [None, Some((main, id.clone()))]);
    let front = s.ds().unwrap();
    assert_eq!((front.branch_of.is_some(), front.doc.pages.iter().position(|p| *p == front.page)), (true, Some(1)));

    // A branch that is gone is a missing tab, not a crash.
    let gone = json!({"windows": [{"tabs": [{"path": paths[0], "branch": "nope"}]}]});
    let mut s = Session::empty();
    let r = s.execute("session.restore", &json!({"session": gone})).unwrap();
    assert_eq!(r["missing"], json!(["A.figcraft"]));
    assert!(s.docs.is_empty(), "its file, opened only for the branch, doesn't stay open");
    // A file that was open already stays open.
    s.execute("file.open", &json!({"path": paths[0]})).unwrap();
    s.execute("session.restore", &json!({"session": gone})).unwrap();
    assert_eq!(names(&s), ["A"]);
    let _ = std::fs::remove_dir_all(dir);
}
