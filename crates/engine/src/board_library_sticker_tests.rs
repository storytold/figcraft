//! Stickers from the file's enabled libraries: a library file marks what it offers as stickers
//! (`library.setStickers`: the whole library, or pages), `board.stickers` lists and searches them
//! beside the built-in ones, `board.sticker {component}` and the Stamp tool place one as an
//! instance stuck to the object under it, counted as an insertion, and the stickers used last are
//! kept with the preferences.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{ClientMsg, LibraryReply, LibraryReq};
use figcraft_doc::{BoardItem, LibraryLink, NodeId, NodeKind};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::board::StickerRef;
use crate::board_tests::{board, id, node};
use crate::live::{Event, HostOptions, LiveLink, NetRequest, Presence, SessionInfo};
use crate::tools::{PointerEvent, PointerKind, ToolId};
use crate::{Prefs, Session};

/// How a test library marks its stickers.
#[derive(Clone, Copy, PartialEq)]
enum Marked {
    /// The page holding the stickers is marked for stickers.
    Page,
    /// The whole library is a sticker library.
    Library,
    /// Nothing is marked.
    Nothing,
}

/// Make a component of a new frame named `name` at `x` on the current page.
fn component(a: &mut Session, name: &str, x: f64) {
    let f = id(&a.execute("frame.create", &json!({"x": x, "y": 0, "width": 80, "height": 60, "name": name})).unwrap(), "id");
    a.execute("component.create", &json!({"ids": [f]})).unwrap();
}

/// Where library file `name` is saved.
fn path_of(name: &str) -> String {
    let tag: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    let path = std::env::temp_dir().join(format!("figcraft-stickers-{tag}-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    path.to_string_lossy().into_owned()
}

/// A library file named `name` with a component for each of `stickers` on its first page and of
/// `others` on a second page, marked as `marked` says: the session, and the first page.
fn library_session(name: &str, stickers: &[&str], others: &[&str], marked: Marked) -> (Session, NodeId) {
    let mut a = Session::new();
    a.execute("file.rename", &json!({"name": name})).unwrap();
    let first = a.page().unwrap();
    for (i, c) in stickers.iter().enumerate() {
        component(&mut a, c, i as f64 * 200.0);
    }
    if !others.is_empty() {
        a.execute("page.add", &json!({"name": "Other"})).unwrap();
        for (i, c) in others.iter().enumerate() {
            component(&mut a, c, i as f64 * 200.0);
        }
    }
    match marked {
        Marked::Page => a.execute("library.setStickers", &json!({"pages": [first]})).unwrap(),
        Marked::Library => a.execute("library.setStickers", &json!({"library": true})).unwrap(),
        Marked::Nothing => Value::Null,
    };
    (a, first)
}

/// [`library_session`] published and saved where a board can enable it: its path.
fn library_file(name: &str, stickers: &[&str], others: &[&str], marked: Marked) -> String {
    let (mut a, _) = library_session(name, stickers, others, marked);
    a.execute("library.publish", &json!({})).unwrap();
    let path = path_of(name);
    a.execute("file.save", &json!({"path": path})).unwrap();
    path
}

/// A board with library `path` enabled: the session and the library's id.
fn board_with(path: &str) -> (Session, String) {
    let mut s = board();
    let lib = s.execute("library.add", &json!({"path": path})).unwrap()["id"].as_str().unwrap().to_string();
    (s, lib)
}

fn names(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(|k| k["name"].as_str().unwrap().to_string()).collect()
}

fn library_stickers(s: &Session) -> Vec<NodeId> {
    s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Sticker { sticker: None, .. }))).map(|n| n.id).collect()
}

#[test]
fn with_no_sticker_library_enabled_only_the_built_in_stickers_show() {
    let mut s = board();
    let built_in = names(&s.execute("board.stickers", &json!({})).unwrap());
    assert_eq!(built_in.len(), figcraft_doc::Sticker::ALL.len());
    // A library that marks no stickers adds none, whatever it and its components are called.
    let path = library_file("Stickers", &["Heart sticker", "Card"], &[], Marked::Nothing);
    s.execute("library.add", &json!({"path": path})).unwrap();
    assert_eq!(names(&s.execute("board.stickers", &json!({})).unwrap()), built_in);
    assert!(crate::board::sticker_libraries(&mut s, false, None).is_empty());
    assert!(s.execute("board.sticker", &json!({"component": "Heart sticker"})).is_err(), "not a sticker");
}

#[test]
fn a_library_sticker_is_found_by_search_placed_stuck_to_its_sticky_and_counted() {
    // The page marked for stickers decides, not the names.
    let path = library_file("Kit", &["Heart", "Party hat"], &["Sticker settings"], Marked::Page);
    let (mut s, lib) = board_with(&path);
    let all = s.execute("board.stickers", &json!({})).unwrap();
    let listed = names(&all);
    assert!(listed.contains(&"Heart".to_string()) && listed.contains(&"Party hat".to_string()), "{listed:?}");
    assert!(!listed.contains(&"Sticker settings".to_string()), "only the marked page's components");
    let heart = all.as_array().unwrap().iter().find(|k| k["name"] == "Heart").unwrap().clone();
    assert_eq!((heart["library"].as_str(), heart["libraryName"].as_str()), (Some(lib.as_str()), Some("Kit")));
    // Part of a name, in any case, filters the list.
    assert_eq!(names(&s.execute("board.stickers", &json!({"query": "HEA"})).unwrap()), ["Heart"]);
    assert!(names(&s.execute("board.stickers", &json!({"query": "rocket"})).unwrap()).iter().all(|n| n.contains("Rocket")));

    let sticky = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let steps = s.undo_depth().0;
    let r = s.execute("board.sticker", &json!({"component": heart["component"], "x": 60, "y": 70})).unwrap();
    let k = id(&r, "id");
    assert_eq!((r["name"].as_str(), r["library"].as_str()), (Some("Heart"), Some(lib.as_str())));
    assert_eq!(s.undo_depth().0, steps + 1, "one undo step");
    assert_eq!(s.selection(), vec![k]);
    let n = node(&s, k);
    assert!(matches!(n.kind, NodeKind::Instance { .. }), "an instance of the library component");
    assert!(matches!(n.board, Some(BoardItem::Sticker { sticker: None, on: Some(o), .. }) if o == sticky));
    assert_eq!(s.doc().unwrap().world_bounds(k).unwrap().center(), Point::new(60.0, 70.0));
    // One insertion of that component in the library's usage.
    let key = NodeId(heart["component"].as_u64().unwrap());
    let inserted: u32 = s.doc().unwrap().libraries.inserted.iter().filter(|c| c.library == lib && c.key == key).map(|c| c.count).sum();
    assert_eq!(inserted, 1);
    // It moves with its sticky, as the built-in stickers do.
    s.execute("transform.move", &json!({"ids": [sticky], "dx": 0, "dy": 300})).unwrap();
    assert_eq!(s.doc().unwrap().world_bounds(k).unwrap().center(), Point::new(60.0, 370.0));
    // Saved and read back, it is still a sticker on its sticky.
    let (back, _) = figcraft_format::from_json(&figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string()).unwrap();
    assert_eq!(back.node(k).unwrap().board, node(&s, k).board);
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(library_stickers(&s).is_empty(), "undo takes it away");
}

#[test]
fn every_component_of_a_sticker_library_is_a_sticker() {
    let path = library_file("Party kit", &["Party hat"], &["Balloon"], Marked::Library);
    let (mut s, _) = board_with(&path);
    let listed = names(&s.execute("board.stickers", &json!({})).unwrap());
    assert!(listed.contains(&"Party hat".to_string()) && listed.contains(&"Balloon".to_string()), "{listed:?}");
    let groups = crate::board::matching_stickers(&crate::board::sticker_libraries(&mut s, false, None), "ball");
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].stickers.iter().map(|k| k.name.as_str()).collect::<Vec<_>>(), ["Balloon"]);
    s.execute("board.sticker", &json!({"component": "Party hat", "x": 0, "y": 0})).unwrap();
    assert_eq!(library_stickers(&s).len(), 1);
}

#[test]
fn marking_stickers_is_published_and_undone_and_refuses_bad_input() {
    let (mut a, first) = library_session("Kit", &["Heart"], &["Card"], Marked::Nothing);
    let other = a.page().unwrap();
    a.execute("library.publish", &json!({})).unwrap();
    // Marking alone is a change to publish, and one undo step.
    let steps = a.undo_depth().0;
    let r = a.execute("library.setStickers", &json!({"pages": [first]})).unwrap();
    assert_eq!(r, json!({"library": false, "pages": [first]}));
    assert_eq!(a.undo_depth().0, steps + 1);
    a.execute("library.publish", &json!({})).unwrap();
    let offered = |a: &Session| {
        let lib = a.doc().unwrap().published.clone().unwrap();
        crate::board::library_stickers(&lib).into_iter().map(|k| k.name).collect::<Vec<_>>()
    };
    assert_eq!(offered(&a), ["Heart"]);
    a.execute("library.setStickers", &json!({"pages": [first], "stickers": false, "library": true})).unwrap();
    a.execute("library.publish", &json!({})).unwrap();
    assert_eq!(offered(&a), ["Heart", "Card"], "a sticker library offers every component");
    a.execute("edit.undo", &json!({})).unwrap();
    a.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(a.execute("library.setStickers", &json!({})).unwrap(), json!({"library": false, "pages": [first]}));
    for p in [
        json!({"library": "yes"}),
        json!({"pages": [other.0 + 9999]}),
        json!({"pages": first.0}),
        json!({"stickers": true}),
        json!({"pages": [first], "stickers": 1}),
    ] {
        assert!(a.execute("library.setStickers", &p).is_err(), "{p}");
    }
    // A mark saved with the file comes back with it.
    let path = path_of("Marks");
    a.execute("file.save", &json!({"path": path})).unwrap();
    let mut b = Session::new();
    b.execute("file.open", &json!({"path": path})).unwrap();
    assert_eq!(b.execute("library.setStickers", &json!({})).unwrap()["pages"], json!([first]));
}

#[test]
fn the_stamp_tool_places_the_library_sticker_picked() {
    let path = library_file("Kit", &["Heart"], &[], Marked::Page);
    let (mut s, lib) = board_with(&path);
    s.execute("tool.stamp", &json!({"component": "Heart"})).unwrap();
    assert!(matches!(&s.tool.board.sticker, Some(StickerRef::Library { library, .. }) if *library == lib));
    for x in [100.0, 400.0] {
        s.pointer(&PointerEvent::at(PointerKind::Down, x, 100.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, x, 100.0, 1.0)).unwrap();
    }
    assert_eq!(library_stickers(&s).len(), 2, "one per click, the tool staying");
    assert_eq!(s.tool.tool, ToolId::Stamp);
    // Picking a built-in sticker or a stamp leaves the library one.
    s.execute("tool.stamp", &json!({"sticker": "sun"})).unwrap();
    assert_eq!(s.tool.board.sticker, Some(figcraft_doc::Sticker::Sun.into()));
}

/// A library sticker picked for the Stamp tool is let go once the file in front doesn't enable its
/// library (another board, or the library removed): clicks place stamps again instead of failing.
#[test]
fn the_stamp_tool_lets_go_of_a_library_sticker_the_file_no_longer_offers() {
    let click = |s: &mut Session| {
        s.pointer(&PointerEvent::at(PointerKind::Down, 100.0, 100.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, 100.0, 100.0, 1.0)).unwrap();
    };
    let stamps = |s: &Session| s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))).count();
    let path = library_file("Kit", &["Heart"], &[], Marked::Page);
    // Another board, without the library, comes to the front.
    let (mut s, _) = board_with(&path);
    s.execute("tool.stamp", &json!({"component": "Heart"})).unwrap();
    s.execute("file.newBoard", &json!({"name": "Other"})).unwrap();
    s.set_tool(ToolId::Stamp);
    click(&mut s);
    assert_eq!((stamps(&s), s.tool.board.sticker.clone()), (1, None));
    // The library removed from the board in front; choosing the Stamp tool again lets go too.
    let (mut s, lib) = board_with(&path);
    s.execute("tool.stamp", &json!({"component": "Heart"})).unwrap();
    s.execute("library.remove", &json!({"id": lib})).unwrap();
    s.execute("tool.stamp", &json!({})).unwrap();
    assert_eq!(s.tool.board.sticker, None);
    click(&mut s);
    assert_eq!(stamps(&s), 1);
    // A component the library doesn't have is still refused by name.
    assert!(s.execute("board.sticker", &json!({"component": "Heart"})).is_err());
}

/// A placement refused after it was made (a version shown read-only), or taken back with a batch
/// whose later step is refused, leaves the stickers used last as they were, with nothing to save.
#[test]
fn a_refused_placement_isnt_remembered() {
    let placed = |s: &Session| s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Sticker { .. }))).count();
    let mut s = board();
    s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap();
    s.execute("file.saveVersion", &json!({"name": "Mine"})).unwrap();
    s.execute("version.preview", &json!({"index": 0})).unwrap();
    s.prefs_unsaved = false;
    assert!(s.execute("board.sticker", &json!({"name": "sun"})).is_err(), "a version shown is read-only");
    assert!(s.prefs.sticker_recents.is_empty() && !s.prefs_unsaved);
    assert_eq!(placed(&s), 0, "rolled back");
    s.execute("version.exitPreview", &json!({})).unwrap();
    s.prefs_unsaved = false;
    let step = |name: &str| json!({"command": "board.sticker", "params": {"name": name}});
    assert!(s.execute("command.batch", &json!({"commands": [step("sun"), step("skull")]})).is_err());
    assert!(s.prefs.sticker_recents.is_empty() && !s.prefs_unsaved, "the batch took the placement back");
    assert_eq!(placed(&s), 0);
    // A batch that succeeds keeps them, and they are saved.
    s.execute("command.batch", &json!({"commands": [step("sun"), step("rocket")]})).unwrap();
    assert_eq!(s.prefs.sticker_recents, [figcraft_doc::Sticker::Rocket.into(), figcraft_doc::Sticker::Sun.into()]);
    assert!(s.prefs_unsaved);
}

/// A picked library sticker its library no longer offers, as the library was last read, is let
/// go: clicks place stamps again.
#[test]
fn the_stamp_tool_lets_go_of_a_sticker_its_library_withdrew() {
    let (mut a, first) = library_session("Kit", &["Heart"], &[], Marked::Page);
    a.execute("library.publish", &json!({})).unwrap();
    let path = path_of("Withdrawn");
    a.execute("file.save", &json!({"path": path})).unwrap();
    let (mut s, _) = board_with(&path);
    s.execute("tool.stamp", &json!({"component": "Heart"})).unwrap();
    // Republished without its sticker page, and read again.
    a.execute("library.setStickers", &json!({"pages": [first], "stickers": false})).unwrap();
    a.execute("library.publish", &json!({})).unwrap();
    a.execute("file.save", &json!({"path": path})).unwrap();
    assert!(!names(&s.execute("board.stickers", &json!({})).unwrap()).contains(&"Heart".to_string()));
    s.pointer(&PointerEvent::at(PointerKind::Down, 100.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 100.0, 100.0, 1.0)).unwrap();
    assert_eq!(s.tool.board.sticker, None);
    assert_eq!(s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))).count(), 1);
}

#[test]
fn the_stickers_used_last_are_kept_with_the_preferences() {
    let path = library_file("Kit", &["Heart", "Star"], &[], Marked::Page);
    let (mut s, lib) = board_with(&path);
    s.prefs_unsaved = false;
    s.execute("board.sticker", &json!({"name": "sun"})).unwrap();
    s.execute("board.sticker", &json!({"component": "Heart"})).unwrap();
    s.execute("board.sticker", &json!({"name": "sun"})).unwrap();
    assert!(s.prefs_unsaved, "kept at once");
    let recents = names(&s.execute("board.stickers", &json!({"recents": true})).unwrap());
    assert_eq!(recents, ["Sun sticker", "Heart"], "newest first, each once");
    // After a restart: the preferences are read back from their file.
    let saved = serde_json::to_value(&s.prefs).unwrap();
    let back: Prefs = serde_json::from_value(saved).unwrap();
    let (mut again, _) = board_with(&path);
    again.prefs = back;
    let list = again.execute("board.stickers", &json!({"recents": true})).unwrap();
    assert_eq!(names(&list), ["Sun sticker", "Heart"]);
    assert_eq!(list[1]["library"].as_str(), Some(lib.as_str()));
    // Without the library the file can't place it: it isn't offered.
    again.execute("library.remove", &json!({"id": lib})).unwrap();
    assert_eq!(names(&again.execute("board.stickers", &json!({"recents": true})).unwrap()), ["Sun sticker"]);
    // A hand-edited file: unreadable entries are left out, and the row keeps its length.
    let mut junk = vec![json!({"sticker": "skull"}), json!(7), json!({"library": 3})];
    junk.extend((0..20).map(|i| json!({"library": "x", "component": i})));
    let read: Prefs = serde_json::from_value(json!({"sticker_recents": junk})).unwrap();
    assert_eq!(read.sticker_recents.len(), crate::board::MAX_RECENT_STICKERS);
    assert!(read.sticker_recents.iter().all(|r| matches!(r, StickerRef::Library { .. })));
}

/// Every server a session would reach.
struct Wire(Arc<Mutex<Vec<String>>>);

impl Wire {
    fn note(&self, what: &str) {
        self.0.lock().unwrap().push(what.into());
    }
}

impl LiveLink for Wire {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        self.note("host");
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        self.note("join");
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {
        self.note("send");
    }
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn library(&mut self, link: &str, _: LibraryReq) -> Result<LibraryReply, String> {
        self.note(link);
        Ok(LibraryReply::Empty)
    }
    fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) -> bool {
        jobs.iter().for_each(|(link, _)| self.note(link));
        true
    }
    fn background(&mut self, _: u64, _: NetRequest) -> bool {
        self.note("background");
        false
    }
}

/// A board shared by someone else may name a team library on any server: listing, picking and
/// placing a sticker of another library doesn't contact it until you add or check it (#1097).
#[test]
fn stickers_ask_no_team_library_you_never_added_or_checked() {
    const TEAM: &str = "ws://elsewhere.example:9/?file=f&token=secret";
    let path = library_file("Kit", &["Heart"], &[], Marked::Page);
    let (mut s, lib) = board_with(&path);
    let team = LibraryLink { id: "team".into(), name: "Team kit".into(), path: TEAM.into(), version: 1, ..Default::default() };
    s.doc_mut().unwrap().libraries_mut().enabled.insert(0, team);
    let sent = Arc::new(Mutex::new(Vec::new()));
    s.live.install(Box::new(Wire(sent.clone())));
    assert!(names(&s.execute("board.stickers", &json!({})).unwrap()).contains(&"Heart".to_string()));
    s.execute("board.stickers", &json!({"recents": true, "query": "he"})).unwrap();
    s.execute("tool.stamp", &json!({"component": "Heart", "library": lib})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Down, 100.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 100.0, 100.0, 1.0)).unwrap();
    s.execute("board.sticker", &json!({"component": "Heart"})).unwrap();
    assert_eq!(library_stickers(&s).len(), 2);
    assert!(sent.lock().unwrap().is_empty(), "no server was asked: {:?}", sent.lock().unwrap());
    // Once you check it, it is asked like any team library you use.
    s.allow_library(TEAM);
    s.execute("board.stickers", &json!({})).unwrap();
    assert_eq!(*sent.lock().unwrap(), [TEAM.to_string()]);
}

#[test]
fn library_stickers_refuse_bad_input() {
    let path = library_file("Kit", &["Heart"], &["Button"], Marked::Page);
    let (mut s, _) = board_with(&path);
    for p in [
        json!({"component": "Nope"}),
        json!({"component": "Button"}),
        json!({"component": ""}),
        json!({"component": true}),
        json!({"component": "Heart", "name": "sun"}),
        json!({"component": "Heart", "library": "Elsewhere"}),
        json!({"component": "Heart", "library": 4}),
        json!({"component": "Heart", "x": f64::MAX}),
    ] {
        assert!(s.execute("board.sticker", &p).is_err(), "{p}");
    }
    assert!(library_stickers(&s).is_empty());
    assert!(s.prefs.sticker_recents.is_empty(), "nothing placed, nothing remembered");
    for p in [json!({"sticker": "sun", "component": "Heart"}), json!({"component": "Button"}), json!({"stamp": "heart", "component": "Heart"})] {
        assert!(s.execute("tool.stamp", &p).is_err(), "{p}");
    }
    for p in [json!({"query": 3}), json!({"recents": "yes"})] {
        assert!(s.execute("board.stickers", &p).is_err(), "{p}");
    }
}
