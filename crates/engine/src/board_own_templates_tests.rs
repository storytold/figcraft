//! Your own board templates: saved from board objects, kept with the preferences, placed as a
//! paste places a copy (same kinds and layout, connectors joining the copies, one undo step),
//! deleted, and every invalid save refused.

use figcraft_doc::{BoardItem, End, NodeId};
use serde_json::{Value, json};

use crate::Session;
use crate::board_tests::{board, id};

/// Two stickies joined by a connector, a shape below; their ids.
fn objects(s: &mut Session) -> Vec<NodeId> {
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "Two"})).unwrap(), "id");
    let k = id(&s.execute("board.connector", &json!({"from": a, "to": b})).unwrap(), "id");
    let c = id(&s.execute("board.shape", &json!({"shape": "ellipse", "x": 100, "y": 400, "width": 200, "height": 100})).unwrap(), "id");
    vec![a, b, k, c]
}

fn ids(v: &Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().map(|i| NodeId(i.as_u64().unwrap())).collect()
}

/// The kinds of board objects among `ids`, sorted, and each one's offset from the first.
fn shape_of(s: &Session, ids: &[NodeId]) -> (Vec<&'static str>, Vec<(i64, i64)>) {
    let doc = s.doc().unwrap();
    let mut kinds: Vec<_> = ids.iter().filter_map(|i| doc.node(*i)?.board.as_ref().map(BoardItem::kind_id)).collect();
    kinds.sort_unstable();
    let o = doc.world_transform(ids[0]).translation();
    let offsets = ids
        .iter()
        .map(|i| {
            let p = doc.world_transform(*i).translation();
            ((p.x - o.x).round() as i64, (p.y - o.y).round() as i64)
        })
        .collect();
    (kinds, offsets)
}

fn names(s: &mut Session) -> Vec<(String, bool)> {
    let list = s.execute("board.templates", &json!({})).unwrap();
    list.as_array().unwrap().iter().map(|t| (t["name"].as_str().unwrap().to_string(), t["builtIn"].as_bool().unwrap())).collect()
}

#[test]
fn a_saved_template_places_a_copy_joined_like_the_original() {
    let mut s = board();
    let made = objects(&mut s);
    s.set_selection(made.clone());
    let r = s.execute("board.saveTemplate", &json!({"name": "  Standup  "})).unwrap();
    assert_eq!(r["name"], "Standup", "the name is trimmed");
    assert_eq!(r["kept"], "session", "a headless session says it doesn't save the preferences");
    assert!(s.prefs_unsaved, "kept with the preferences");
    assert!(names(&mut s).contains(&("Standup".into(), false)), "listed after the built-in ones, as yours");
    assert!(names(&mut s).iter().take_while(|(_, b)| *b).count() >= 5);

    let before = s.doc().unwrap().nodes().count();
    let placed = ids(&s.execute("board.template", &json!({"name": "standup", "x": 3000, "y": 3000})).unwrap());
    assert_eq!(placed.len(), made.len());
    assert!(placed.iter().all(|p| !made.contains(p)), "new layers");
    assert_eq!(s.selection(), placed, "what it placed is selected");
    assert_eq!(shape_of(&s, &placed), shape_of(&s, &made), "the same kinds, laid out the same");
    let doc = s.doc().unwrap();
    assert!(doc.bounds_of(&placed).unwrap().x0 >= 2999.0, "where it was asked to go");
    // The copied connector joins the copied stickies, not the originals.
    let Some(BoardItem::Connector(c)) = placed.iter().find_map(|i| doc.node(*i)?.board.clone().filter(|b| matches!(b, BoardItem::Connector(_))))
    else {
        panic!("a connector was placed")
    };
    for end in [c.from, c.to] {
        assert!(matches!(end, End::Node { node, .. } if placed.contains(&node)), "{end:?} joins a copy");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().nodes().count(), before, "one undo step");

    // In another board too: it's in the preferences, not the file.
    s.execute("file.newBoard", &json!({})).unwrap();
    assert_eq!(ids(&s.execute("board.template", &json!({"name": "Standup"})).unwrap()).len(), made.len());

    s.execute("board.deleteTemplate", &json!({"name": "STANDUP"})).unwrap();
    assert!(!names(&mut s).iter().any(|(n, _)| n == "Standup"), "deleted");
    assert!(s.execute("board.template", &json!({"name": "Standup"})).is_err());
    assert!(s.execute("board.deleteTemplate", &json!({"name": "Standup"})).is_err(), "nothing left to delete");
}

#[test]
fn invalid_saves_are_refused_and_change_nothing() {
    let mut s = board();
    let made = objects(&mut s);
    let save = |s: &mut Session, p: Value| s.execute("board.saveTemplate", &p);
    s.set_selection(Vec::new());
    assert!(save(&mut s, json!({"name": "Nothing"})).is_err(), "nothing selected");
    // A built-in's id or name in any case, folded as your own names are (a Kelvin sign `K`, a long `ſ`).
    let reserved = ["Kanban board", "retrospective", "Kanban", "\u{212A}anban", "Retro\u{17F}pective"];
    for name in [json!(""), json!("   "), json!("x".repeat(81))].into_iter().chain(reserved.map(|n| json!(n))) {
        assert!(save(&mut s, json!({"name": name, "ids": made})).is_err(), "{name}");
    }
    assert!(s.prefs.board_templates.is_empty() && !s.prefs_unsaved);
    for name in reserved {
        assert!(s.execute("board.deleteTemplate", &json!({"name": name})).is_err(), "{name}: nothing of yours to delete");
        let placed = s.execute("board.template", &json!({"name": name, "x": 0, "y": 0})).unwrap();
        assert!(["kanban", "retrospective"].contains(&placed["name"].as_str().unwrap()), "{name}: the built-in places");
    }

    save(&mut s, json!({"name": "Mine", "ids": [made[0]]})).unwrap();
    assert!(save(&mut s, json!({"name": "mine", "ids": made})).is_err(), "the same name without replace");
    save(&mut s, json!({"name": "Mine", "ids": made, "replace": true})).unwrap();
    assert_eq!(s.prefs.board_templates.len(), 1, "replaced, not added");
    let placed = ids(&s.execute("board.template", &json!({"name": "Mine"})).unwrap());
    assert_eq!(placed.len(), made.len(), "the replacement is what places");

    let mut design = Session::new();
    design.execute("file.new", &json!({})).unwrap();
    assert!(design.execute("board.saveTemplate", &json!({"name": "Mine"})).is_err(), "boards only");
}

#[test]
fn a_stored_template_that_cant_be_read_is_skipped_with_a_warning() {
    let mut s = board();
    let made = objects(&mut s);
    s.prefs.board_templates.push(json!({"name": "Broken", "layers": "not layers"}));
    s.prefs.board_templates.push(json!(42));
    s.execute("board.saveTemplate", &json!({"name": "Fine", "ids": made})).unwrap();
    let list = s.execute("board.templates", &json!({})).unwrap();
    let broken = list.as_array().unwrap().iter().find(|t| t["name"] == "Broken").unwrap();
    assert!(broken["warning"].is_string(), "{broken}");
    assert!(s.execute("board.template", &json!({"name": "Broken"})).is_err(), "refused, not a panic");
    assert!(s.execute("board.template", &json!({"name": "Fine"})).is_ok(), "the others still work");
    s.execute("board.deleteTemplate", &json!({"name": "Broken"})).unwrap();
    // The entry without a name is listed under an id that deletes it.
    let list = s.execute("board.templates", &json!({})).unwrap();
    let nameless = list.as_array().unwrap().iter().find(|t| t["builtIn"] == false && t["warning"].is_string()).unwrap()["id"].clone();
    assert!(save_named(&mut s, nameless.as_str().unwrap(), &made).is_err(), "no template takes the id {nameless} as its name");
    s.execute("board.deleteTemplate", &json!({"name": nameless})).unwrap();
    assert_eq!(s.prefs.board_templates.len(), 1, "only the readable one is left");
    // A settings file whose templates aren't a list reads as none, keeping the other preferences.
    let prefs: crate::Prefs = serde_json::from_value(json!({"board_templates": "oops", "nudge_small": 3.0})).unwrap();
    assert!(prefs.board_templates.is_empty() && prefs.nudge_small == 3.0);
}

fn save_named(s: &mut Session, name: &str, ids: &[NodeId]) -> crate::Result<Value> {
    s.execute("board.saveTemplate", &json!({"name": name, "ids": ids}))
}

#[test]
fn names_match_in_any_case_beyond_english() {
    let mut s = board();
    let made = objects(&mut s);
    save_named(&mut s, "Équipe", &made).unwrap();
    assert!(save_named(&mut s, "équipe", &made).is_err(), "the same name in another case asks for replace");
    assert!(s.execute("board.template", &json!({"name": "ÉQUIPE"})).is_ok(), "placed by either spelling");
    s.execute("board.deleteTemplate", &json!({"name": "équipe"})).unwrap();
    assert!(s.prefs.board_templates.is_empty());
    // Greek has two small forms of one capital.
    save_named(&mut s, "Σχέδιο σ", &made).unwrap();
    assert!(save_named(&mut s, "Σχέδιο ς", &made).is_err(), "the other small sigma asks for replace");
    assert!(s.execute("board.template", &json!({"name": "ΣΧΈΔΙΟ Σ"})).is_ok(), "placed by either spelling");
    s.execute("board.deleteTemplate", &json!({"name": "σχέδιο ς"})).unwrap();
    assert!(s.prefs.board_templates.is_empty());
    // German's capital sharp s, its small form and `ss` are one name.
    save_named(&mut s, "Straße", &made).unwrap();
    assert!(save_named(&mut s, "STRAẞE", &made).is_err(), "the capital sharp s asks for replace");
    assert!(save_named(&mut s, "strasse", &made).is_err(), "so does ss");
    assert!(s.execute("board.template", &json!({"name": "STRAẞE"})).is_ok(), "placed by either spelling");
    s.execute("board.deleteTemplate", &json!({"name": "STRAẞE"})).unwrap();
    assert!(s.prefs.board_templates.is_empty());
    // Turkish dotless ı is a letter of its own: two names, each placed and deleted by its own.
    save_named(&mut s, "kır", &made[..1]).unwrap();
    save_named(&mut s, "kir", &made).unwrap();
    let placed = |s: &mut Session, name: &str| ids(&s.execute("board.template", &json!({"name": name})).unwrap()).len();
    assert_eq!((placed(&mut s, "kır"), placed(&mut s, "KIR")), (1, made.len()), "each placed by its own name");
    s.execute("board.deleteTemplate", &json!({"name": "kır"})).unwrap();
    assert_eq!(names(&mut s).iter().filter(|(_, b)| !b).map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["kir"]);
}

#[test]
fn a_template_whose_layers_dont_fit_together_is_listed_with_a_warning_and_not_placed() {
    let mut s = board();
    let made = objects(&mut s);
    save_named(&mut s, "Fine", &made).unwrap();
    let good = s.prefs.board_templates[0].clone();
    let broken = |name: &str, f: &dyn Fn(&mut Value)| {
        let mut t = good.clone();
        t["name"] = json!(name);
        f(&mut t);
        t
    };
    let first_layer = |t: &mut Value| t["layers"][0][1][0].clone();
    // A group of two shapes, saved, then its root made a shape that keeps the group's layers.
    let shape = |s: &mut Session, x: i64| {
        id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": x, "y": 800, "width": 50, "height": 50})).unwrap(), "id")
    };
    let pair = [shape(&mut s, 0), shape(&mut s, 100)];
    let group = id(&s.execute("object.group", &json!({"ids": pair})).unwrap(), "id");
    save_named(&mut s, "Leaf", &[group]).unwrap();
    let mut leaf = s.prefs.board_templates.pop().unwrap();
    assert!(leaf["layers"][0][1][0]["children"].as_array().is_some_and(|c| c.len() == 2), "the group holds both shapes");
    leaf["layers"][0][1][0]["type"] = json!("rectangle");
    s.prefs.board_templates.extend([
        leaf,
        // A root that isn't among its layers.
        broken("No root", &|t| t["layers"][0][0] = json!(u64::MAX)),
        // A layer saved twice.
        broken("Twice", &|t| {
            let first = first_layer(t);
            t["layers"][0][1].as_array_mut().unwrap().push(first);
        }),
        // A root that is its own child.
        broken("Loop", &|t| {
            let root = t["layers"][0][0].clone();
            t["layers"][0][1][0]["children"] = json!([root.clone()]);
            t["layers"][0][1][0]["parent"] = root;
        }),
    ]);
    let list = s.execute("board.templates", &json!({})).unwrap();
    for name in ["Leaf", "No root", "Twice", "Loop"] {
        let t = list.as_array().unwrap().iter().find(|t| t["name"] == name).unwrap();
        assert!(t["warning"].is_string(), "{t}");
        let before = s.doc().unwrap().nodes().count();
        assert!(s.execute("board.template", &json!({"name": name})).is_err(), "{name} is refused");
        assert_eq!(s.doc().unwrap().nodes().count(), before, "{name} leaves the board as it was");
        s.execute("board.deleteTemplate", &json!({"name": name})).unwrap();
    }
    assert_eq!(s.prefs.board_templates, [good], "each deleted, the readable one left");
}

/// Two app windows' sessions on one kept list: what each saves or deletes is checked against and
/// applied to the list as kept now.
fn windows(kept: Vec<Value>) -> (Session, Session, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
    let list = std::sync::Arc::new(std::sync::Mutex::new(kept));
    let window = || {
        let mut s = board();
        s.prefs.board_templates = list.lock().unwrap().clone();
        let list = list.clone();
        s.template_store = Some(std::sync::Arc::new(move |change: &mut dyn FnMut(Vec<Value>) -> crate::Result<Vec<Value>>| {
            let mut kept = list.lock().unwrap();
            *kept = change(kept.clone())?;
            Ok(kept.clone())
        }));
        s
    };
    (window(), window(), list)
}

#[test]
fn a_save_is_checked_against_the_templates_kept_now() {
    let (mut a, mut b, kept) = windows(Vec::new());
    let made = objects(&mut a);
    let mine = objects(&mut b);
    assert_eq!(save_named(&mut a, "Standup", &made).unwrap()["kept"], "preferences");
    // B read the templates before A saved: its save of the same name still asks for replace.
    assert!(save_named(&mut b, "standup", &mine[..1]).is_err(), "not saved over without asking");
    assert_eq!(*kept.lock().unwrap(), a.prefs.board_templates, "A's stays kept");
    b.execute("board.saveTemplate", &json!({"name": "standup", "ids": &mine[..1], "replace": true})).unwrap();
    assert_eq!(kept.lock().unwrap().len(), 1, "replaced when asked");

    // A template almost as large as all of them may be, saved by A, counts for B's save too.
    let pad = "x".repeat(crate::board_own_templates::MAX_TOTAL_BYTES - 1000);
    kept.lock().unwrap().push(json!({"name": "Big", "pad": pad}));
    let before = kept.lock().unwrap().clone();
    assert!(save_named(&mut b, "More", &mine).is_err(), "over the total");
    assert_eq!(*kept.lock().unwrap(), before, "nothing kept changed");
}

#[test]
fn a_template_without_a_name_is_deleted_from_the_kept_list() {
    let (mut a, _, kept) = windows(vec![json!("not a template"), json!({"name": "Fine"})]);
    let list = a.execute("board.templates", &json!({})).unwrap();
    let nameless = list.as_array().unwrap().iter().find(|t| t["builtIn"] == false && t["name"] != "Fine").unwrap()["id"].clone();
    a.execute("board.deleteTemplate", &json!({"name": nameless})).unwrap();
    assert_eq!(*kept.lock().unwrap(), [json!({"name": "Fine"})], "gone from what is kept");
    assert_eq!(a.prefs.board_templates, [json!({"name": "Fine"})]);
}

#[test]
fn templates_together_stay_under_the_total_cap() {
    let mut s = board();
    let made = objects(&mut s);
    // A stored template almost as large as all of them may be.
    let pad = "x".repeat(crate::board_own_templates::MAX_TOTAL_BYTES - 1000);
    s.prefs.board_templates.push(json!({"name": "Big", "pad": pad}));
    assert!(save_named(&mut s, "More", &made).is_err(), "over the total");
    assert_eq!(s.prefs.board_templates.len(), 1, "nothing saved");
    // The one replaced doesn't count.
    s.execute("board.saveTemplate", &json!({"name": "Big", "ids": made, "replace": true})).unwrap();
    assert!(s.prefs.board_templates[0].get("pad").is_none(), "replaced");
}

#[test]
fn a_template_too_large_to_keep_is_refused() {
    let mut s = board();
    let mut many = Vec::new();
    for i in 0..(crate::board_own_templates::MAX_LAYERS / 2 + 1) {
        many.push(id(&s.execute("board.sticky", &json!({"x": (i % 50) * 300, "y": (i / 50) * 300})).unwrap(), "id"));
    }
    let r = s.execute("board.saveTemplate", &json!({"name": "Huge", "ids": many}));
    assert!(r.is_err(), "over the layer cap: {r:?}");
    assert!(s.prefs.board_templates.is_empty());
}

/// A store that counts how often it is asked to load.
#[derive(Debug, Default)]
struct Counting(std::sync::atomic::AtomicUsize);

impl figcraft_doc::ImageLoader for Counting {
    fn store_id(&self) -> u64 {
        0
    }
    fn load(&self, _: &str) -> Option<std::sync::Arc<Vec<u8>>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        None
    }
    fn stream_to(&self, _: &str, _: &mut dyn std::io::Write) -> std::io::Result<bool> {
        Ok(false)
    }
}

#[test]
fn an_image_too_large_to_keep_is_refused_before_it_is_read() {
    let mut s = board();
    let a = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("fill.add", &json!({"ids": [a], "paint": {"type": "image", "image": "big"}})).unwrap();
    let store = std::sync::Arc::new(Counting::default());
    let big = figcraft_doc::ImageData::lazy("big".into(), crate::board_own_templates::MAX_BYTES as u64, 10, 10, store.clone());
    s.doc_mut().unwrap().images.insert("big".into(), big);
    let r = s.execute("board.saveTemplate", &json!({"name": "Photo", "ids": [a]}));
    assert!(r.is_err(), "over the size cap: {r:?}");
    assert!(s.prefs.board_templates.is_empty());
    assert_eq!(store.0.load(std::sync::atomic::Ordering::SeqCst), 0, "refused without reading the image");
}

#[test]
fn a_template_with_a_damaged_image_is_listed_with_a_warning_and_not_placed() {
    let mut s = board();
    let a = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("fill.add", &json!({"ids": [a], "paint": {"type": "image", "image": "pic"}})).unwrap();
    s.doc_mut().unwrap().images.insert("pic".into(), figcraft_doc::ImageData::new(std::sync::Arc::new(vec![1, 2, 3]), 2, 2));
    s.execute("board.saveTemplate", &json!({"name": "Photo", "ids": [a]})).unwrap();
    s.prefs.board_templates[0]["images"]["pic"]["data"] = json!("not base64!");
    let list = s.execute("board.templates", &json!({})).unwrap();
    let photo = list.as_array().unwrap().iter().find(|t| t["name"] == "Photo").unwrap();
    assert!(photo["warning"].is_string(), "{photo}");
    let before = s.doc().unwrap().nodes().count();
    assert!(s.execute("board.template", &json!({"name": "Photo"})).is_err(), "refused, not placed without its image");
    assert_eq!(s.doc().unwrap().nodes().count(), before);
}

#[test]
fn an_image_missing_from_the_file_is_reported_when_saved() {
    let mut s = board();
    let a = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("fill.add", &json!({"ids": [a], "paint": {"type": "image", "image": "gone"}})).unwrap();
    assert!(!s.doc().unwrap().images.contains_key("gone"));
    let out = s.execute("board.saveTemplate", &json!({"name": "Photo", "ids": [a]})).unwrap();
    assert!(out["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("gone")))), "{out}");
}

/// The connector among `ids`, as placed.
fn connector(s: &Session, ids: &[NodeId]) -> figcraft_doc::Connector {
    let doc = s.doc().unwrap();
    ids.iter()
        .find_map(|i| match doc.node(*i)?.board.clone()? {
            BoardItem::Connector(c) => Some(c),
            _ => None,
        })
        .expect("a connector was placed")
}

#[test]
fn a_connectors_free_ends_move_with_the_placed_copy() {
    let mut s = board();
    let k = id(&s.execute("board.connector", &json!({"from": {"x": 0, "y": 0}, "to": {"x": 300, "y": 100}})).unwrap(), "id");
    s.execute("board.saveTemplate", &json!({"name": "Arrow", "ids": [k]})).unwrap();
    let b = s.doc().unwrap().bounds_of(&[k]).unwrap();
    let placed = ids(&s.execute("board.template", &json!({"name": "Arrow", "x": 3000, "y": 2000})).unwrap());
    let c = connector(&s, &placed);
    let (dx, dy) = (3000.0 - b.x0, 2000.0 - b.y0);
    assert_eq!(c.from, End::Point { x: dx, y: dy }, "its start moved with it");
    assert_eq!(c.to, End::Point { x: 300.0 + dx, y: 100.0 + dy }, "its end moved with it");
    let p = s.doc().unwrap().bounds_of(&placed).unwrap();
    assert!((p.x0 - 3000.0).abs() < 1.0 && (p.y0 - 2000.0).abs() < 1.0, "drawn where it was placed: {p:?}");
    assert!((p.width() - b.width()).abs() < 1.0 && (p.height() - b.height()).abs() < 1.0, "the same size");
}

#[test]
fn a_connector_with_one_free_end_moves_it_and_joins_the_copy() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap(), "id");
    let k = id(&s.execute("board.connector", &json!({"from": a, "to": {"x": 600, "y": 300}})).unwrap(), "id");
    let Some(BoardItem::Connector(before)) = s.doc().unwrap().node(k).unwrap().board.clone() else { panic!("a connector") };
    s.execute("board.saveTemplate", &json!({"name": "Lead", "ids": [a, k]})).unwrap();
    let b = s.doc().unwrap().bounds_of(&[a, k]).unwrap();
    let placed = ids(&s.execute("board.template", &json!({"name": "Lead", "x": 3000, "y": 2000})).unwrap());
    let c = connector(&s, &placed);
    assert!(matches!(c.from, End::Node { node, .. } if placed.contains(&node)), "{:?} joins the copied sticky", c.from);
    let End::Point { x, y } = before.to else { panic!("a free end") };
    assert_eq!(c.to, End::Point { x: x + 3000.0 - b.x0, y: y + 2000.0 - b.y0 }, "its free end moved with it");
    let p = s.doc().unwrap().bounds_of(&placed).unwrap();
    assert!((p.width() - b.width()).abs() < 1.0 && (p.height() - b.height()).abs() < 1.0, "laid out as saved: {p:?} vs {b:?}");
}

#[test]
fn an_instance_of_a_main_left_out_is_placed_detached() {
    // Made the same way in two boards, the mains have the same id in both.
    let mut s = board();
    let (main, inst) = main_and_instance(&mut s, "#3366FF");
    s.execute("board.saveTemplate", &json!({"name": "Card", "ids": [inst]})).unwrap();
    s.execute("file.newBoard", &json!({})).unwrap();
    let (other, _) = main_and_instance(&mut s, "#FF0000");
    assert_eq!(other, main, "the other board's main has the saved instance's main's id");
    let placed = ids(&s.execute("board.template", &json!({"name": "Card", "x": 0, "y": 600})).unwrap());
    let fills = placed_fills(&s, &placed);
    assert!(fills.iter().any(|f| f.starts_with("3366FF")), "it looks as it did: {fills:?}");
    assert!(!fills.iter().any(|f| f.starts_with("FF0000")), "not as the other main: {fills:?}");
}

#[test]
fn an_instance_saved_beside_its_main_names_no_other_main() {
    // A main and its instance saved as two objects: a paste joins copies only within one object.
    let mut s = board();
    let (main, inst) = main_and_instance(&mut s, "#3366FF");
    s.execute("board.saveTemplate", &json!({"name": "Pair", "ids": [main, inst]})).unwrap();
    s.execute("file.newBoard", &json!({})).unwrap();
    let (other, _) = main_and_instance(&mut s, "#FF0000");
    assert_eq!(other, main, "the other board's main has the saved main's id");
    let placed = ids(&s.execute("board.template", &json!({"name": "Pair", "x": 0, "y": 600})).unwrap());
    let fills = placed_fills(&s, &placed);
    assert!(!fills.iter().any(|f| f.starts_with("FF0000")), "nothing looks like the other main: {fills:?}");
    assert_eq!(fills.iter().filter(|f| f.starts_with("3366FF")).count(), 2, "both look as they did: {fills:?}");
}

#[test]
fn an_instance_nested_in_another_is_saved_on_its_own() {
    let mut s = board();
    let (icon, _) = main_and_instance(&mut s, "#3366FF");
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 400, "width": 200, "height": 200})).unwrap(), "id");
    s.execute("instance.create", &json!({"component": icon, "x": 8, "y": 8, "parent": f})).unwrap();
    let card = id(&s.execute("component.create", &json!({"ids": [f]})).unwrap(), "id");
    let outer = id(&s.execute("instance.create", &json!({"component": card, "x": 600, "y": 400})).unwrap(), "id");
    let doc = s.doc().unwrap();
    let nested = doc
        .subtree(outer)
        .into_iter()
        .find(|i| *i != outer && matches!(doc.node(*i).unwrap().kind, figcraft_doc::NodeKind::Instance { .. }))
        .expect("the instance inside the card's instance");
    s.execute("board.saveTemplate", &json!({"name": "Icon", "ids": [nested]})).unwrap();
    assert!(matches!(s.doc().unwrap().node(outer).unwrap().kind, figcraft_doc::NodeKind::Instance { .. }), "saving leaves the file as it was");
    s.execute("file.newBoard", &json!({})).unwrap();
    let placed = ids(&s.execute("board.template", &json!({"name": "Icon", "x": 0, "y": 0})).unwrap());
    assert_eq!(placed.len(), 1);
    let fills = placed_fills(&s, &placed);
    assert!(fills.iter().any(|f| f.starts_with("3366FF")), "it looks as it did: {fills:?}");
}

/// A board rectangle filled `fill` made a main, and an instance of it beside it.
fn main_and_instance(s: &mut Session, fill: &str) -> (NodeId, NodeId) {
    let r = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("node.set", &json!({"id": r, "props": {"fill": fill}})).unwrap();
    let main = id(&s.execute("component.create", &json!({"ids": [r]})).unwrap(), "id");
    let inst = id(&s.execute("instance.create", &json!({"component": main, "x": 400, "y": 0})).unwrap(), "id");
    (main, inst)
}

/// The first fills of `placed` and everything in them, as hex; every instance among them is of a
/// main placed with it.
fn placed_fills(s: &Session, placed: &[NodeId]) -> Vec<String> {
    let doc = s.doc().unwrap();
    let all: Vec<NodeId> = placed.iter().flat_map(|p| doc.subtree(*p)).collect();
    for i in &all {
        if let figcraft_doc::NodeKind::Instance { component, .. } = doc.node(*i).unwrap().kind {
            assert!(all.contains(&component), "an instance placed names a main it didn't bring: {component:?}");
        }
    }
    all.iter().filter_map(|i| doc.node(*i)?.fills.first()?.solid_color()).map(|c| c.to_hex().to_ascii_uppercase()).collect()
}

#[test]
fn a_bound_layer_keeps_the_value_it_showed() {
    let mut s = board();
    let r = id(&s.execute("board.shape", &json!({"shape": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "brand", "type": "color", "value": "#3366FF"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [r], "field": "fill", "variable": "brand"})).unwrap();
    s.execute("board.saveTemplate", &json!({"name": "Brand", "ids": [r]})).unwrap();
    // The same variable id now holds another value, as an unrelated variable of another file could.
    s.execute("variable.set", &json!({"variable": "brand", "value": "#FF0000"})).unwrap();
    let placed = ids(&s.execute("board.template", &json!({"name": "Brand", "x": 0, "y": 600})).unwrap());
    let n = s.doc().unwrap().node(placed[0]).unwrap();
    assert!(n.bound.is_empty(), "unbound: {:?}", n.bound);
    let fill = n.fills.first().and_then(|f| f.solid_color()).map(|c| c.to_hex().to_ascii_uppercase());
    assert!(fill.as_deref().is_some_and(|f| f.starts_with("3366FF")), "{fill:?}");
}
