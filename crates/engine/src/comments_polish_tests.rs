//! Comment polish: pins that follow their layers (and stay put when the layers go), messages you
//! edit and delete, reactions, @mentions, read state, filters and sorting, links that reveal a
//! thread, and files from before all this.

use figcraft_doc::{Comment, NodeId, mention_ranges};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn frame(s: &mut Session, x: f64, y: f64, name: &str) -> NodeId {
    let f = s.execute("node.create", &json!({"type": "frame", "x": x, "y": y, "width": 200, "height": 200, "name": name})).unwrap();
    id_of(&f["id"]).unwrap()
}

fn add(s: &mut Session, x: f64, y: f64, text: &str, author: &str) -> u64 {
    s.execute("comment.add", &json!({"x": x, "y": y, "text": text, "author": author, "anchor": true})).unwrap()["id"].as_u64().unwrap()
}

fn list(s: &mut Session, p: Value) -> Vec<u64> {
    s.execute("comment.list", &p).unwrap()["comments"].as_array().unwrap().iter().map(|c| c["id"].as_u64().unwrap()).collect()
}

fn comment(s: &Session, id: u64) -> Comment {
    s.doc().unwrap().comment(id).unwrap().clone()
}

#[test]
fn deleting_the_layer_keeps_the_pin_where_it_was() {
    let mut s = Session::new();
    let outer = frame(&mut s, 100.0, 100.0, "Screen");
    let inner =
        id_of(&s.execute("node.create", &json!({"type": "frame", "parent": outer, "x": 20, "y": 20, "width": 50, "height": 50})).unwrap()["id"])
            .unwrap();
    let c = add(&mut s, 130.0, 140.0, "Nested", "You");
    assert_eq!(comment(&s, c).anchor, Some(inner));
    // Deleting the inner frame pins the comment to the outer one, at the same spot.
    s.execute("edit.delete", &json!({"ids": [inner]})).unwrap();
    assert_eq!(comment(&s, c).anchor, Some(outer));
    assert_eq!(comment(&s, c).position(s.doc().unwrap()), (130.0, 140.0));
    // …which it then follows.
    s.execute("node.set", &json!({"id": outer, "props": {"x": 200}})).unwrap();
    assert_eq!(comment(&s, c).position(s.doc().unwrap()), (230.0, 140.0));
    // Deleting the outer frame leaves it on the page, where it last was.
    s.execute("edit.delete", &json!({"ids": [outer]})).unwrap();
    assert_eq!(comment(&s, c).anchor, None);
    assert_eq!(comment(&s, c).position(s.doc().unwrap()), (230.0, 140.0));
    // Undo puts the frame and the pin back together.
    assert!(s.undo().unwrap());
    assert_eq!(comment(&s, c).anchor, Some(outer));
}

#[test]
fn pins_follow_their_layer_to_another_page_and_can_be_moved() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let f = frame(&mut s, 0.0, 0.0, "Card");
    let g = frame(&mut s, 400.0, 0.0, "Other");
    let c = add(&mut s, 50.0, 60.0, "Here", "You");
    let p2 = id_of(&s.execute("page.add", &json!({"name": "Two"})).unwrap()["id"]).unwrap();
    s.execute("page.select", &json!({"id": p1})).unwrap();
    s.execute("object.moveToPage", &json!({"ids": [f], "page": p2})).unwrap();
    assert_eq!(comment(&s, c).page, p2);
    assert_eq!(comment(&s, c).anchor, Some(f));
    // Moving a pin onto another frame pins it there; `anchor: false` leaves it on the page.
    s.execute("object.moveToPage", &json!({"ids": [f], "page": p1})).unwrap();
    s.execute("comment.move", &json!({"id": c, "x": 450, "y": 20})).unwrap();
    assert_eq!(comment(&s, c).anchor, Some(g));
    assert_eq!(comment(&s, c).position(s.doc().unwrap()), (450.0, 20.0));
    s.execute("comment.move", &json!({"id": c, "x": 1000, "y": 20, "anchor": false})).unwrap();
    assert_eq!(comment(&s, c).anchor, None);
}

#[test]
fn only_authors_edit_and_delete_their_messages() {
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "First", "You");
    s.execute("comment.reply", &json!({"id": c, "text": "Second", "author": "Sam"})).unwrap();
    // Sam's reply isn't yours to edit or delete, nor is your thread Sam's to delete.
    assert!(s.execute("comment.edit", &json!({"id": c, "reply": 0, "text": "Nope"})).is_err());
    assert!(s.execute("comment.delete", &json!({"id": c, "reply": 0})).is_err());
    assert!(s.execute("comment.delete", &json!({"id": c, "author": "Sam"})).is_err());
    assert!(s.execute("comment.edit", &json!({"id": c, "reply": -1, "text": "x"})).is_err());
    assert!(s.execute("comment.edit", &json!({"id": c, "reply": 5, "text": "x"})).is_err());
    s.execute("comment.edit", &json!({"id": c, "text": "  First, edited  "})).unwrap();
    let m = comment(&s, c).first;
    assert_eq!(m.text, "First, edited");
    assert!(m.edited > 0);
    s.execute("comment.edit", &json!({"id": c, "reply": 0, "text": "Second!", "author": "Sam"})).unwrap();
    assert_eq!(comment(&s, c).replies[0].text, "Second!");
    s.execute("comment.delete", &json!({"id": c, "reply": 0, "author": "Sam"})).unwrap();
    assert!(comment(&s, c).replies.is_empty());
    // Your name from Preferences signs and owns your comments.
    s.execute("pref.userName", &json!({"name": "  Ada  "})).unwrap();
    let d = s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Mine"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(comment(&s, d).first.author, "Ada");
    assert!(s.execute("comment.delete", &json!({"id": c})).is_err());
    s.execute("comment.delete", &json!({"id": d})).unwrap();
    s.execute("pref.userName", &json!({"name": " "})).unwrap();
    assert_eq!(s.prefs.user_name, "You");
}

#[test]
fn a_renamed_person_sees_you_threads_as_mine_but_changes_nothing_under_you() {
    // A shared file's "You" messages may be anyone's: the file can't say which "You" wrote them.
    // Renaming from the default (the normal `pref.userName` path) keeps them in Mine, and nothing
    // more: edits, deletes, reactions and read marks act under the real name only.
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "First", "You");
    s.execute("comment.reply", &json!({"id": c, "text": "A reply"})).unwrap();
    s.execute("comment.react", &json!({"id": c, "emoji": "👍"})).unwrap();
    s.execute("pref.userName", &json!({"name": "Ada"})).unwrap();
    assert!(s.prefs.was_default_name);
    assert_eq!(list(&mut s, json!({"page": "all", "filter": "mine"})), vec![c], "still Mine");

    assert!(s.execute("comment.edit", &json!({"id": c, "text": "No"})).is_err());
    assert!(s.execute("comment.edit", &json!({"id": c, "reply": 0, "text": "No"})).is_err());
    assert!(s.execute("comment.delete", &json!({"id": c, "reply": 0})).is_err());
    assert!(s.execute("comment.delete", &json!({"id": c})).is_err());
    assert_eq!(comment(&s, c).first.text, "First");

    // A toggle adds Ada's reaction and leaves the one signed "You".
    assert_eq!(s.execute("comment.react", &json!({"id": c, "emoji": "👍"})).unwrap()["on"], true);
    assert_eq!(comment(&s, c).first.reactions[0].users, ["You", "Ada"]);
    // Marking unread for Ada leaves the "You" reader alone.
    s.execute("comment.markRead", &json!({"id": c})).unwrap();
    s.execute("comment.markRead", &json!({"id": c, "read": false})).unwrap();
    assert!(!comment(&s, c).is_unread("You"));
}

#[test]
fn a_thread_mentioning_you_stays_mine_after_the_rename() {
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "Can @You check this?", "Sam");
    s.execute("pref.userName", &json!({"name": "Ada"})).unwrap();
    assert_eq!(list(&mut s, json!({"page": "all", "filter": "mine"})), [c], "@You still names the renamed person");
    assert!(list(&mut s, json!({"page": "all", "filter": "mine", "author": "Lee"})).is_empty(), "nobody else is @You");
}

#[test]
fn an_at_you_mention_reports_the_renamed_person_as_you() {
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "Can @You check this?", "You");
    s.execute("pref.userName", &json!({"name": "Ada"})).unwrap();
    let listed = s.execute("comment.list", &json!({"page": "all"})).unwrap();
    assert_eq!(listed["comments"][0]["mentions"][0]["you"], true, "comment.list: @You is the renamed person");
    let prompt = s.execute("comment.prompt", &json!({"ids": [c]})).unwrap();
    assert_eq!(prompt["comments"][0]["mentions"][0]["you"], true, "comment.prompt: the same");
    let other = s.execute("comment.list", &json!({"page": "all", "author": "Lee"})).unwrap();
    assert_eq!(other["comments"][0]["mentions"][0]["you"], false, "nobody else is @You");
}

#[test]
fn a_profile_that_always_had_a_name_has_no_claim_on_you_messages() {
    // Opening a shared file whose comments were signed with the default: someone who never signed
    // as "You" in this profile doesn't see them as theirs (nor edits or deletes them).
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "Can @You check this?", "You");
    s.prefs.user_name = "Grace".into();
    assert!(!s.prefs.was_default_name);
    assert!(list(&mut s, json!({"page": "all", "filter": "mine"})).is_empty(), "not Mine");
    assert!(s.execute("comment.edit", &json!({"id": c, "text": "No"})).is_err());
    assert!(s.execute("comment.delete", &json!({"id": c})).is_err());
    // A later rename keeps it that way: the profile still never was the default.
    s.execute("pref.userName", &json!({"name": "Grace Hopper"})).unwrap();
    assert!(s.execute("comment.edit", &json!({"id": c, "text": "No"})).is_err());
}

#[test]
fn reactions_toggle_per_person() {
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "Ship it?", "You");
    s.execute("comment.reply", &json!({"id": c, "text": "Yes", "author": "Sam"})).unwrap();
    assert_eq!(s.execute("comment.react", &json!({"id": c, "emoji": "👍"})).unwrap()["on"], true);
    s.execute("comment.react", &json!({"id": c, "emoji": "👍", "author": "Sam"})).unwrap();
    s.execute("comment.react", &json!({"id": c, "emoji": "🎉", "reply": 0})).unwrap();
    let m = comment(&s, c);
    assert_eq!(m.first.reactions[0].users, vec!["You", "Sam"]);
    assert_eq!(m.replies[0].reactions[0].emoji, "🎉");
    // Toggling off removes the person; the last one removes the reaction. `on` forces a state.
    assert_eq!(s.execute("comment.react", &json!({"id": c, "emoji": "👍"})).unwrap()["on"], false);
    s.execute("comment.react", &json!({"id": c, "emoji": "👍", "author": "Sam", "on": false})).unwrap();
    s.execute("comment.react", &json!({"id": c, "emoji": "👍", "author": "Sam", "on": false})).unwrap();
    assert!(comment(&s, c).first.reactions.is_empty());
    for bad in [json!(""), json!("two words"), json!("x".repeat(40)), json!(null)] {
        assert!(s.execute("comment.react", &json!({"id": c, "emoji": bad})).is_err());
    }
    // Reactions are one undo step each.
    assert!(s.undo().unwrap());
    assert_eq!(comment(&s, c).first.reactions[0].users, vec!["Sam"]);
}

#[test]
fn mentions_and_people() {
    let people = ["Sam", "Sam Lee", "Ada"];
    let t = "Hi @sam lee and @Ada, not me@Ada or @Adam";
    let r = mention_ranges(t, &people);
    assert_eq!(r.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), vec!["@sam lee", "@Ada"]);
    assert!(mention_ranges("@", &people).is_empty());
    assert!(mention_ranges("é@Sam", &people).is_empty());
    assert_eq!(mention_ranges("(@Sam)", &people).len(), 1);
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "Ask @Ada", "Sam");
    s.execute("comment.react", &json!({"id": c, "emoji": "👀", "author": "Lin"})).unwrap();
    let p = s.execute("comment.people", &json!({})).unwrap();
    // Ada was only @mentioned, and is listed too (#1415).
    assert_eq!(p["people"], json!(["Ada", "Lin", "Sam"]));
    assert_eq!(p["you"], "You");
    // A thread you're mentioned in is yours.
    assert!(comment(&s, c).involves("Ada"));
    assert!(!comment(&s, c).involves("You"));
}

#[test]
fn read_state_follows_new_messages() {
    let mut s = Session::new();
    let c = add(&mut s, 0.0, 0.0, "From Sam", "Sam");
    assert!(comment(&s, c).is_unread("You"));
    assert!(!comment(&s, c).is_unread("Sam"));
    assert_eq!(list(&mut s, json!({"filter": "unread"})), vec![c]);
    let before = s.ds().unwrap().history.undo.len();
    assert_eq!(s.execute("comment.markRead", &json!({"id": c})).unwrap()["changed"], 1);
    assert!(list(&mut s, json!({"filter": "unread"})).is_empty());
    // Read state isn't an undo step, and marking what's already read changes nothing.
    assert_eq!(s.ds().unwrap().history.undo.len(), before);
    let doc = s.ds().unwrap().doc.clone();
    s.execute("comment.markRead", &json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &s.ds().unwrap().doc));
    // A reply makes it unread for everyone else; mark unread puts it back.
    s.execute("comment.reply", &json!({"id": c, "text": "More", "author": "Sam"})).unwrap();
    assert!(comment(&s, c).is_unread("You"));
    s.execute("comment.markRead", &json!({})).unwrap();
    s.execute("comment.markRead", &json!({"link": format!("figcraft://comment/{c}"), "read": false})).unwrap();
    assert!(comment(&s, c).is_unread("You"));
    assert!(!comment(&s, c).is_unread("Sam"));
    assert!(s.execute("comment.markRead", &json!({"link": "nope"})).is_err());
}

#[test]
fn files_from_before_load_and_count_as_read() {
    let old = json!({"id": 3, "page": 1, "x": 5.0, "y": 6.0, "anchor": null, "author": "Sam", "text": "Old", "created": 10,
        "resolved": false, "replies": [{"author": "Lin", "text": "Reply", "created": 11}]});
    let mut c: Comment = serde_json::from_value(old).unwrap();
    assert_eq!(c.first.author, "Sam");
    assert_eq!(c.replies[0].text, "Reply");
    assert!(!c.is_unread("You"));
    // The first message's fields stay on the comment itself; defaults are left out.
    let v = serde_json::to_value(&c).unwrap();
    assert_eq!(v["text"], "Old");
    assert!(v.get("first").is_none() && v.get("readBy").is_none() && v.get("read_by").is_none() && v.get("edited").is_none());
    // Marking an old thread unread keeps everyone else's read.
    assert!(c.set_read("Sam", false));
    assert!(c.is_unread("Sam"));
    assert!(!c.is_unread("Lin"));
    let back: Comment = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert_eq!(back, c);
}

#[test]
fn filters_sort_search_and_frames() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let home = frame(&mut s, 0.0, 0.0, "Home");
    let a = add(&mut s, 10.0, 10.0, "Logo too big", "Sam");
    let b = add(&mut s, 500.0, 500.0, "Loose note @You", "Lin");
    let p2 = id_of(&s.execute("page.add", &json!({"name": "Two"})).unwrap()["id"]).unwrap();
    let c = add(&mut s, 0.0, 0.0, "Second page", "You");
    s.execute("page.select", &json!({"id": p1})).unwrap();
    s.execute("comment.resolve", &json!({"id": a})).unwrap();
    // Make `a` the most recently active thread.
    if let Some(m) = s.doc_mut().unwrap().comment_mut(a) {
        m.first.created = 9_999_999_999;
    }
    assert_eq!(list(&mut s, json!({})), vec![a, b]);
    // By date: latest activity first. By page: the first page's threads (latest first), then the next.
    let mut by_date = vec![a];
    by_date.extend(newest_first(&s, &[b, c]));
    assert_eq!(list(&mut s, json!({"page": "all"})), by_date);
    assert_eq!(list(&mut s, json!({"page": "all", "sort": "page"})), vec![a, b, c]);
    assert_eq!(list(&mut s, json!({"page": "all", "filter": "open"})).len(), 2);
    assert_eq!(list(&mut s, json!({"page": "all", "filter": "resolved"})), vec![a]);
    // Yours: threads you wrote in or are mentioned in.
    let mine = list(&mut s, json!({"page": "all", "filter": "mine"}));
    assert!(mine.contains(&b) && mine.contains(&c) && !mine.contains(&a));
    assert_eq!(list(&mut s, json!({"page": "all", "query": "LOGO"})), vec![a]);
    // The frame's name matches too, and each thread names its frame and page.
    assert_eq!(list(&mut s, json!({"page": "all", "query": "home"})), vec![a]);
    assert_eq!(list(&mut s, json!({"frame": home})), vec![a]);
    let all = s.execute("comment.list", &json!({"page": "all"})).unwrap();
    let ja = all["comments"].as_array().unwrap().iter().find(|j| j["id"] == a).unwrap().clone();
    assert_eq!(ja["frameName"], "Home");
    assert_eq!(ja["pageName"], "Page 1");
    assert_eq!(ja["link"], format!("figcraft://comment/{a}"));
    assert_eq!(list(&mut s, json!({"page": p2})), vec![c]);
    assert!(s.execute("comment.list", &json!({"filter": "weird"})).is_err());
    assert!(s.execute("comment.list", &json!({"sort": "weird"})).is_err());
}

/// `ids` newest first, as the date sort orders them.
fn newest_first(s: &Session, ids: &[u64]) -> Vec<u64> {
    let doc = s.doc().unwrap();
    let mut v = ids.to_vec();
    v.sort_by_key(|i| {
        let c = doc.comment(*i).unwrap();
        (std::cmp::Reverse(c.last_activity()), std::cmp::Reverse(c.id))
    });
    v
}

#[test]
fn links_open_and_zoom_to_a_thread() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    frame(&mut s, 1000.0, 1000.0, "Far");
    let c = add(&mut s, 1050.0, 1060.0, "Look here", "Sam");
    let link = s.execute("comment.link", &json!({"id": c})).unwrap()["link"].as_str().unwrap().to_string();
    s.execute("page.add", &json!({"name": "Elsewhere"})).unwrap();
    assert_ne!(s.page().unwrap(), p1);
    s.ui_requests.clear();
    let r = s.execute("comment.open", &json!({"link": link})).unwrap();
    assert_eq!(r["id"], c);
    assert_eq!(r["unread"], false);
    assert_eq!(s.page().unwrap(), p1);
    let v = &s.ds().unwrap().view;
    assert!(v.zoom <= 1.0 && (v.cx - 1100.0).abs() < 1.0 && (v.cy - 1100.0).abs() < 1.0);
    assert!(s.ui_requests.iter().any(|u| u.kind == "comment.open" && u.data["id"] == c));
    // Centre keeps the zoom.
    s.execute("view.set", &json!({"zoom": 3, "cx": 0, "cy": 0})).unwrap();
    s.execute("comment.open", &json!({"id": c, "view": "center"})).unwrap();
    let v = &s.ds().unwrap().view;
    assert_eq!((v.zoom, v.cx, v.cy), (3.0, 1050.0, 1060.0));
    assert!(s.execute("comment.open", &json!({"id": c, "view": "nowhere"})).is_err());
    assert!(s.execute("comment.open", &json!({"link": "figcraft://comment/99"})).is_err());
    // Zooming to a cluster of pins at least doubles the zoom.
    let d = add(&mut s, 1052.0, 1061.0, "Near", "Sam");
    s.execute("view.set", &json!({"zoom": 0.1})).unwrap();
    let z = s.execute("comment.zoom", &json!({"ids": [c, d]})).unwrap()["zoom"].as_f64().unwrap();
    assert!(z >= 0.2);
    assert!(s.execute("comment.zoom", &json!({"ids": [12345]})).is_err());
}

#[test]
fn zoom_to_spread_out_comments_keeps_both_pins_in_view() {
    let mut s = Session::new();
    let a = add(&mut s, 0.0, 0.0, "Left", "Sam");
    let b = add(&mut s, 800.0, 0.0, "Right", "Sam");
    s.execute("view.set", &json!({"zoom": 1, "cx": 400, "cy": 0, "vw": 1200, "vh": 800})).unwrap();

    s.execute("comment.zoom", &json!({"ids": [a, b]})).unwrap();

    let v = &s.ds().unwrap().view;
    let (left, _) = v.origin();
    let right = left + v.vw / v.zoom;
    assert!(left <= 0.0 && right >= 800.0, "both pins should fit in the visible range {left}..{right}");
}

#[test]
fn next_steps_through_the_list_across_pages() {
    let mut s = Session::new();
    let a = add(&mut s, 0.0, 0.0, "One", "Sam");
    s.execute("page.add", &json!({"name": "Two"})).unwrap();
    let b = add(&mut s, 0.0, 0.0, "Two", "Sam");
    // Page order: `a` (first page), then `b`.
    let step = |s: &mut Session, from: Option<u64>, dir: i32| {
        s.execute("comment.next", &json!({"id": from, "dir": dir, "page": "all", "sort": "page"})).unwrap()["id"].as_u64().unwrap()
    };
    assert_eq!(step(&mut s, None, 1), a);
    let first_page = s.doc().unwrap().pages[0];
    assert_eq!(s.page().unwrap(), first_page);
    assert_eq!(step(&mut s, Some(a), 1), b);
    assert_ne!(s.page().unwrap(), first_page);
    // The ends stay put.
    assert_eq!(step(&mut s, Some(b), 1), b);
    assert_eq!(step(&mut s, Some(b), -1), a);
    assert_eq!(step(&mut s, Some(a), -1), a);
    assert_eq!(step(&mut s, None, -1), b);
    // Stepping reads the threads.
    assert!(!comment(&s, a).is_unread("You") && !comment(&s, b).is_unread("You"));
    assert!(s.execute("comment.next", &json!({"page": "all", "filter": "resolved"})).is_err());
}

#[test]
fn prompt_briefs_a_thread_for_an_agent() {
    let mut s = Session::new();
    let f = frame(&mut s, 100.0, 100.0, "Button");
    let c = add(&mut s, 150.0, 160.0, "Make the padding 12", "You");
    s.execute("comment.reply", &json!({"id": c, "text": "Agreed", "author": "Sam"})).unwrap();
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(r["truncated"], false);
    let text = r["text"].as_str().unwrap();
    assert!(text.contains("# FigCraft feedback"));
    assert!(text.contains("Make the padding 12"));
    assert!(text.contains("Button"));
    assert!(text.contains(&format!("node {f}")));
    assert!(text.contains("Replies:") && text.contains("Sam: Agreed"));
    assert!(text.contains(&format!("figcraft://comment/{c}")));
    assert!(text.contains("comment.reply") && text.contains("comment.resolve"));
    let list = r["comments"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], c);
    assert_eq!(list[0]["anchor"].as_u64(), Some(f.0));
}

#[test]
fn prompt_filters_and_explicit_ids() {
    let mut s = Session::new();
    let a = add(&mut s, 0.0, 0.0, "First", "You");
    let b = add(&mut s, 10.0, 10.0, "Second", "You");
    s.execute("comment.resolve", &json!({"id": b})).unwrap();
    let open = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(open["count"], 1);
    assert_eq!(open["comments"][0]["id"], a);
    let all = s.execute("comment.prompt", &json!({"includeResolved": true})).unwrap();
    assert_eq!(all["count"], 2);
    let resolved = s.execute("comment.prompt", &json!({"filter": "resolved"})).unwrap();
    assert_eq!(resolved["count"], 1);
    assert_eq!(resolved["comments"][0]["id"], b);
    let one = s.execute("comment.prompt", &json!({"ids": [b]})).unwrap();
    assert_eq!(one["count"], 1);
    assert!(one["text"].as_str().unwrap().contains("Second"));
    assert!(s.execute("comment.prompt", &json!({"ids": []})).is_err());
    assert!(s.execute("comment.prompt", &json!({"ids": [999]})).is_err());
    assert!(s.execute("comment.prompt", &json!({"filter": "weird"})).is_err());
    assert!(s.execute("comment.prompt", &json!({"sort": "weird"})).is_err());
    assert!(s.execute("comment.prompt", &json!({"page": 999})).is_err());
}

#[test]
fn prompt_reads_every_page_by_default() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let a = add(&mut s, 10.0, 10.0, "One", "You");
    let p2 = id_of(&s.execute("page.add", &json!({"name": "Two"})).unwrap()["id"]).unwrap();
    s.execute("page.select", &json!({"id": p2})).unwrap();
    let b = add(&mut s, 10.0, 10.0, "Two", "You");
    let all = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(all["count"], 2);
    let one = s.execute("comment.prompt", &json!({"page": p1.0})).unwrap();
    assert_eq!(one["count"], 1);
    assert_eq!(one["comments"][0]["id"], a);
    let two = s.execute("comment.prompt", &json!({"page": p2.0})).unwrap();
    assert_eq!(two["comments"][0]["id"], b);
}

#[test]
fn prompt_is_bounded_and_empty_is_safe() {
    let mut s = Session::new();
    let empty = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(empty["count"], 0);
    assert!(empty["text"].as_str().unwrap().contains("No comments match"));
    for i in 0..201 {
        add(&mut s, f64::from(i), 0.0, "Fix", "You");
    }
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(r["count"], 201);
    assert_eq!(r["truncated"], true);
    assert!(r["text"].as_str().unwrap().contains("Truncated: 1 more"));
    let briefs = r["comments"].as_array().unwrap();
    assert_eq!(briefs.len(), 200, "bounded metadata, not every thread");
    assert!(briefs[0]["replies"].as_u64().is_some(), "a reply count, not the replies");
}

#[test]
fn prompt_stops_inside_one_huge_thread_without_splitting_a_character() {
    let mut s = Session::new();
    let id = add(&mut s, 10.0, 20.0, "Start", "You");
    let body = "é".repeat(4096);
    for _ in 0..40 {
        s.execute("comment.reply", &json!({"id": id, "text": body, "author": "Sam"})).unwrap();
    }
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(r["truncated"], true);
    let text = r["text"].as_str().unwrap();
    assert!(text.len() <= 256 * 1024, "{} bytes", text.len());
    assert!(text.contains("Truncated") && text.contains("last thread is too long"), "{text}");
    let briefs = r["comments"].as_array().unwrap();
    assert_eq!(briefs.len(), 1);
    assert!(briefs[0]["replies"].as_u64() == Some(40), "a reply count, not the replies");
    assert!(briefs[0]["preview"].as_str().is_some_and(|p| p.chars().count() <= 161));
    assert!(serde_json::to_string(&briefs).unwrap().len() < 2_000, "the metadata stays bounded");
}

#[test]
fn prompt_truncates_a_huge_document_name_even_with_no_comments() {
    let mut s = Session::new();
    s.doc_mut().unwrap().name = "x".repeat(300_000);
    let empty = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(empty["count"], 0);
    assert_eq!(empty["truncated"], true);
    let text = empty["text"].as_str().unwrap();
    assert!(text.len() <= 256 * 1024, "{} bytes", text.len());
    assert!(text.contains("Document name or path is truncated"), "{text}");

    add(&mut s, 10.0, 20.0, "Fix", "You");
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    assert_eq!(r["count"], 1);
    assert_eq!(r["truncated"], true);
    let text = r["text"].as_str().unwrap();
    assert!(text.len() <= 256 * 1024, "{} bytes", text.len());
    assert!(text.contains("Document name or path is truncated"), "{text}");
}

#[test]
fn prompt_keeps_control_characters_out_of_single_line_fields() {
    let mut s = Session::new();
    s.doc_mut().unwrap().name = "Doc\nName".into();
    let page = s.page().unwrap();
    s.doc_mut().unwrap().node_mut(page).unwrap().name = "Pa\nge".into();
    frame(&mut s, 100.0, 100.0, "Fra\nme");
    let id = add(&mut s, 150.0, 160.0, "Fix", "Bad\nAuthor");
    s.execute("comment.reply", &json!({"id": id, "text": "Reply", "author": "Re\nplier"})).unwrap();
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    let text = r["text"].as_str().unwrap();
    for (bad, good) in
        [("Doc\nName", "Doc Name"), ("Pa\nge", "Pa ge"), ("Fra\nme", "Fra me"), ("Bad\nAuthor", "Bad Author"), ("Re\nplier", "Re plier")]
    {
        assert!(!text.contains(bad), "{bad:?} in {text}");
        assert!(text.contains(good), "{good:?} in {text}");
    }
    assert!(text.contains("untrusted feedback data"), "{text}");
}

#[test]
fn prompt_normalizes_carriage_returns_in_messages() {
    let mut s = Session::new();
    let id = add(&mut s, 10.0, 20.0, "First\r\nSecond\rThird", "You");
    s.execute("comment.reply", &json!({"id": id, "text": "A\rB\r\nC", "author": "Sam"})).unwrap();
    let r = s.execute("comment.prompt", &json!({})).unwrap();
    let text = r["text"].as_str().unwrap();
    assert!(!text.contains('\r'), "{text:?}");
    let quoted: Vec<&str> = text.lines().filter(|l| l.starts_with("> ")).collect();
    assert!(quoted.contains(&"> First") && quoted.contains(&"> Second") && quoted.contains(&"> Third"), "{text}");
    assert!(text.contains("- Sam: A B"), "{text}");
}

#[test]
fn comment_tool_click_asks_for_a_point_and_drag_for_an_area() {
    use crate::tools::{PointerEvent, PointerKind, ToolId};
    let at = |kind, x, y| PointerEvent::at(kind, x, y, 1.0);
    let mut s = Session::new();
    s.set_tool(ToolId::Comment);
    let last = |s: &Session| s.ui_requests.iter().rev().find(|r| r.kind == "comment.new").map(|r| r.data.clone());
    // A press asks for nothing yet: the release says what it was.
    s.pointer(&at(PointerKind::Down, 300.0, 200.0)).unwrap();
    assert!(last(&s).is_none());
    // A drag up and to the left marks out a region, shown while it goes on.
    s.pointer(&at(PointerKind::Move, 180.0, 120.0)).unwrap();
    let shown = s.tool.overlay.comment_area.expect("the region shows while dragging");
    assert!(shown[0] < shown[2] && shown[1] < shown[3]);
    s.pointer(&at(PointerKind::Up, 180.0, 120.0)).unwrap();
    assert!(s.tool.overlay.comment_area.is_none(), "it goes when let go");
    let req = last(&s).expect("an area comment is asked for");
    assert_eq!((req["x"].as_f64(), req["y"].as_f64()), (Some(180.0), Some(120.0)), "from its top-left corner");
    assert!(req["width"].as_f64().unwrap() > 0.0 && req["height"].as_f64().unwrap() > 0.0, "{req}");
    // A click (a wobble inside the slop) asks for a comment on the point pressed.
    s.ui_requests.clear();
    s.pointer(&at(PointerKind::Down, 50.0, 60.0)).unwrap();
    s.pointer(&at(PointerKind::Move, 51.0, 61.0)).unwrap();
    assert!(s.tool.overlay.comment_area.is_none());
    s.pointer(&at(PointerKind::Up, 51.0, 61.0)).unwrap();
    let req = last(&s).expect("a point comment is asked for");
    assert_eq!((req["x"].as_f64(), req["y"].as_f64()), (Some(50.0), Some(60.0)));
    assert!(req.get("width").is_none(), "{req}");
    // A flat drag (no height) is a click too.
    s.ui_requests.clear();
    s.pointer(&at(PointerKind::Down, 50.0, 60.0)).unwrap();
    s.pointer(&at(PointerKind::Up, 150.0, 60.0)).unwrap();
    assert!(last(&s).unwrap().get("width").is_none());
}

/// Whether two regions' corners (page points, from the pin's) are the same.
fn same_corners(a: [figcraft_doc::geom::Point; 4], b: [figcraft_doc::geom::Point; 4]) -> bool {
    a.iter().zip(b.iter()).all(|(p, q)| (*p - *q).hypot() < 1e-6)
}

#[test]
fn an_area_keeps_its_place_on_turned_frames_when_posted_moved_and_reanchored() {
    use figcraft_doc::geom::{Point, Vec2};
    let mut s = Session::new();
    let turned = frame(&mut s, 0.0, 0.0, "Turned");
    s.execute("node.set", &json!({"id": turned, "props": {"rotation": 30}})).unwrap();
    let other = frame(&mut s, 600.0, 0.0, "Other");
    s.execute("node.set", &json!({"id": other, "props": {"rotation": -45}})).unwrap();
    // Somewhere well inside the turned frame, found from its own space.
    let mid = s.doc().unwrap().world_transform(turned) * Point::new(100.0, 100.0);
    let (x, y, w, h) = (mid.x - 30.0, mid.y - 20.0, 60.0, 40.0);
    let drawn = [Point::new(x, y), Point::new(x + w, y), Point::new(x + w, y + h), Point::new(x, y + h)];
    let id =
        s.execute("comment.add", &json!({"x": x, "y": y, "width": w, "height": h, "text": "Here", "anchor": true})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(comment(&s, id).anchor, Some(turned));
    let at = |s: &Session| comment(s, id).area_corners(s.doc().unwrap()).unwrap();
    assert!(same_corners(at(&s), drawn), "posted where it was drawn: {:?}", at(&s));
    let listed = s.execute("comment.list", &json!({})).unwrap();
    let size = &listed["comments"][0]["area"];
    assert!((size["width"].as_f64().unwrap() - w).abs() < 1e-6 && (size["height"].as_f64().unwrap() - h).abs() < 1e-6, "{size}");
    // Moved onto a frame turned the other way, the region goes along with the pin unchanged.
    let to = s.doc().unwrap().world_transform(other) * Point::new(100.0, 100.0);
    s.execute("comment.move", &json!({"id": id, "x": to.x, "y": to.y})).unwrap();
    assert_eq!(comment(&s, id).anchor, Some(other));
    let d = Vec2::new(to.x - x, to.y - y);
    assert!(same_corners(at(&s), drawn.map(|p| p + d)), "moved as previewed: {:?}", at(&s));
    // Its frame deleted, it stays where it was on the page.
    let before = at(&s);
    s.execute("edit.delete", &json!({"ids": [other]})).unwrap();
    assert_eq!(comment(&s, id).anchor, None);
    assert!(same_corners(at(&s), before), "kept in place: {:?}", at(&s));
}

#[test]
fn zooming_into_a_cluster_of_area_comments_follows_the_pins_not_the_regions() {
    let mut s = Session::new();
    // Two comments on one big section, their pins a few units apart.
    let mut ids = Vec::new();
    for x in [100, 108] {
        let r = s.execute("comment.add", &json!({"x": x, "y": 100, "width": 3000, "height": 2000, "text": "Section"})).unwrap();
        ids.push(r["id"].as_u64().unwrap());
    }
    s.execute("view.set", &json!({"zoom": 1, "cx": 104, "cy": 100})).unwrap();
    let before = s.ds().unwrap().view.zoom;
    let after = s.execute("comment.zoom", &json!({"ids": ids})).unwrap()["zoom"].as_f64().unwrap();
    assert!(after > before * 2.0, "the pins come apart: {before} → {after}");
}

#[test]
fn opening_an_area_comment_centred_zooms_out_only_as_far_as_its_region_needs() {
    let mut s = Session::new();
    let big = s.execute("comment.add", &json!({"x": 0, "y": 0, "width": 3000, "height": 2000, "text": "Big"})).unwrap()["id"].as_u64().unwrap();
    let small = s.execute("comment.add", &json!({"x": 10, "y": 10, "width": 40, "height": 30, "text": "Small"})).unwrap()["id"].as_u64().unwrap();
    let point = s.execute("comment.add", &json!({"x": 500, "y": 500, "text": "Point"})).unwrap()["id"].as_u64().unwrap();
    s.execute("view.set", &json!({"zoom": 4, "cx": 0, "cy": 0})).unwrap();
    // Too big for the view at this zoom: zoomed out until the whole region shows.
    s.execute("comment.open", &json!({"id": big, "view": "center"})).unwrap();
    let v = s.ds().unwrap().view.clone();
    assert!(v.zoom < 4.0 && 3000.0 * v.zoom <= v.vw && 2000.0 * v.zoom <= v.vh, "zoom {} in {}×{}", v.zoom, v.vw, v.vh);
    assert!((v.cx - 1500.0).abs() < 1e-6 && (v.cy - 1000.0).abs() < 1e-6);
    // A region that fits keeps the zoom; a point comment is only centred, as before.
    s.execute("view.set", &json!({"zoom": 4})).unwrap();
    s.execute("comment.open", &json!({"id": small, "view": "center"})).unwrap();
    assert_eq!(s.ds().unwrap().view.zoom, 4.0);
    s.execute("comment.open", &json!({"id": point, "view": "center"})).unwrap();
    let v = &s.ds().unwrap().view;
    assert_eq!((v.zoom, v.cx, v.cy), (4.0, 500.0, 500.0));
}

#[test]
fn area_comments_follow_their_frame_and_keep_the_thread_workflow() {
    let mut s = Session::new();
    let screen = frame(&mut s, 100.0, 100.0, "Screen");
    // The region pokes out of the frame at the top-left, but its middle is inside: it pins there.
    let r = s.execute("comment.add", &json!({"x": 90, "y": 90, "width": 80, "height": 60, "text": "Spacing here", "anchor": true})).unwrap();
    let id = r["id"].as_u64().unwrap();
    assert_eq!(comment(&s, id).anchor, Some(screen));
    let doc = s.doc().unwrap();
    let b = comment(&s, id).area_bounds(doc).unwrap();
    assert!(b.width() > 0.0 && b.height() > b.width() / 2.0 && b.x0 < 100.0);
    // It moves with its frame, and the list reports its region.
    s.execute("node.set", &json!({"id": screen, "props": {"x": 400}})).unwrap();
    let listed = s.execute("comment.list", &json!({})).unwrap();
    let c = &listed["comments"][0];
    assert!(c["x"].as_f64().unwrap() > 300.0);
    assert!(c["area"]["width"].as_f64().unwrap() > c["area"]["height"].as_f64().unwrap());
    let moved = comment(&s, id).area_bounds(s.doc().unwrap()).unwrap();
    assert!(moved.x0 > b.x0 && (moved.width() - b.width()).abs() < 1e-9);
    // Replies and resolve work as on any thread; a reply reopens it.
    s.execute("comment.resolve", &json!({"id": id})).unwrap();
    s.execute("comment.reply", &json!({"id": id, "text": "Fixed?", "author": "Sam"})).unwrap();
    assert!(!comment(&s, id).resolved && comment(&s, id).area.is_some());
    // Opening it centred puts the region's middle, not its pin, in the middle of the view.
    s.execute("comment.open", &json!({"id": id, "view": "center"})).unwrap();
    let v = &s.ds().unwrap().view;
    let mid = comment(&s, id).area_bounds(s.doc().unwrap()).unwrap().center();
    assert!((v.cx - mid.x).abs() < 1e-6 && (v.cy - mid.y).abs() < 1e-6, "{} {}", v.cx, v.cy);
    // The brief for an AI agent says it is about a region.
    let p = s.execute("comment.prompt", &json!({"ids": [id]})).unwrap();
    assert!(p["text"].as_str().unwrap().contains("- Area:"), "{p}");
    // A point comment reports no region; a region needs both sides, each positive.
    let point = add(&mut s, 10.0, 10.0, "Point", "You");
    assert!(comment(&s, point).area.is_none());
    for bad in [json!({"width": 10}), json!({"width": 0, "height": 5}), json!({"width": -4, "height": 5}), json!({"width": "x", "height": 5})] {
        let mut p = json!({"x": 0, "y": 0, "text": "t"});
        p.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        assert!(s.execute("comment.add", &p).is_err(), "{p}");
    }
    // The region survives a save and a load.
    let saved = serde_json::to_string(&comment(&s, id)).unwrap();
    let back: Comment = serde_json::from_str(&saved).unwrap();
    assert_eq!(back.area, comment(&s, id).area);
    // Files from before area comments read as point comments.
    let old: Comment = serde_json::from_str(&serde_json::to_string(&comment(&s, point)).unwrap()).unwrap();
    assert!(old.area.is_none() && !serde_json::to_string(&old).unwrap().contains("area"));
}

#[test]
fn reading_and_unreading_a_comment_leaves_a_saved_file_clean() {
    let mut s = Session::new();
    let c = add(&mut s, 10.0, 20.0, "Check the spacing", "Sam");
    let dir = std::env::temp_dir().join(format!("figcraft-4408-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("comments-clean.figcraft").to_string_lossy().to_string();
    s.execute("file.save", &json!({"path": path})).unwrap();
    assert!(!s.ds().unwrap().is_dirty(), "just saved");
    assert!(comment(&s, c).is_unread("You"));

    // Reading via comment.open (also permitted in Dev Mode) marks the thread read without dirtying the file.
    assert!(crate::devinspect::dev_mode_allows("comment.open") && crate::devinspect::dev_mode_allows("comment.markRead"));
    let undo_before = s.ds().unwrap().history.undo.len();
    s.execute("comment.open", &json!({"id": c, "view": "keep"})).unwrap();
    assert!(!comment(&s, c).is_unread("You"));
    assert_eq!(s.ds().unwrap().history.undo.len(), undo_before);
    assert!(!s.ds().unwrap().is_dirty(), "opening an unread comment must not dirty a saved file");

    // Marking unread and stepping via comment.next also keep the file clean.
    s.execute("comment.markRead", &json!({"id": c, "read": false})).unwrap();
    assert!(comment(&s, c).is_unread("You"));
    assert!(!s.ds().unwrap().is_dirty(), "marking a comment unread must not dirty a saved file");
    s.execute("comment.next", &json!({"filter": "unread"})).unwrap();
    assert!(!comment(&s, c).is_unread("You"));
    assert!(!s.ds().unwrap().is_dirty(), "stepping to an unread comment must not dirty a saved file");

    // An autosave checkpoint after a read receipt must not see a fake change.
    s.prefs.auto_save = true;
    let checkpoint = s.ds().unwrap().doc.clone();
    s.ds_mut().unwrap().mark_checkpoint("v1".into());
    s.execute("comment.markRead", &json!({"id": c, "read": false})).unwrap();
    assert!(!std::sync::Arc::ptr_eq(&checkpoint, &s.ds().unwrap().doc));
    assert!(!s.ds().unwrap().changed_since_checkpoint(), "read receipt alone must not trigger a checkpoint");
    assert_eq!(s.execute("version.autosave", &json!({})).unwrap()["saved"], false);

    // An external save on disk refreshes cleanly without a false conflict when only read state changed.
    let mut external = Session::empty();
    external.execute("file.open", &json!({"path": path})).unwrap();
    external.execute("shape.rectangle", &json!({"x": 5, "y": 5, "width": 30, "height": 20})).unwrap();
    external.execute("file.save", &json!({})).unwrap();
    let refreshed = s.execute("file.refresh", &json!({})).unwrap();
    assert_eq!(refreshed["refreshed"].as_array().map(Vec::len), Some(1), "external save must reload without conflict: {refreshed}");
    assert!(refreshed["conflicts"].as_array().is_none_or(Vec::is_empty), "no disk conflict: {refreshed}");

    // Real comment edits still dirty the file; undoing them clears dirty even after a read receipt.
    s.execute("comment.markRead", &json!({"id": c})).unwrap();
    assert!(!s.ds().unwrap().is_dirty());
    s.execute("comment.resolve", &json!({"id": c})).unwrap();
    assert!(s.ds().unwrap().is_dirty(), "resolving a comment is a real document edit");
    assert!(s.undo().unwrap());
    assert!(!s.ds().unwrap().is_dirty(), "undoing the real edit clears dirty even with a read receipt");

    // Closing a tab whose only change is comment read state succeeds without force.
    assert!(s.execute("file.close", &json!({})).is_ok(), "closing after only reading comments must not prompt");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reading_a_comment_on_a_branch_tab_leaves_the_main_file_clean() {
    let mut s = Session::new();
    let c = add(&mut s, 10.0, 20.0, "Branch note", "Sam");
    let dir = std::env::temp_dir().join(format!("figcraft-4408-branch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("branch-comments.figcraft").to_string_lossy().into_owned();
    s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
    assert_eq!(s.active, 1);
    s.execute("file.save", &json!({"path": path})).unwrap();
    assert!(!s.docs[0].is_dirty(), "main file clean after save");
    assert!(!s.docs[1].is_dirty(), "branch tab clean after save");

    // Reading a comment on the branch tab and running another command (which runs branches::sync)
    // must carry the receipt into the branch without marking the main file dirty.
    s.execute("comment.open", &json!({"id": c, "view": "keep"})).unwrap();
    assert!(!comment(&s, c).is_unread("You"));
    s.execute("branch.list", &json!({})).unwrap();
    assert!(!s.docs[1].is_dirty(), "branch tab remains clean");
    assert!(!s.docs[0].is_dirty(), "reading a comment on a branch tab must not dirty the main file");
    assert!(!crate::branches::needs_copy(&s, &s.docs[0]), "main file needs no recovery copy");
    assert!(!s.docs[0].branches[0].head.comment(c).unwrap().is_unread("You"), "read receipt carried into branch head");

    // Marking unread on the branch tab and switching tabs also leaves the main file clean.
    s.execute("comment.markRead", &json!({"id": c, "read": false})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    assert!(!s.docs[0].is_dirty(), "unreading a comment on a branch tab must not dirty the main file");
    assert!(s.docs[0].branches[0].head.comment(c).unwrap().is_unread("You"));

    // A real content edit on the branch tab must still mark the main file dirty.
    s.execute("doc.switch", &json!({"index": 1})).unwrap();
    s.execute("comment.markRead", &json!({"id": c})).unwrap();
    s.execute("comment.resolve", &json!({"id": c})).unwrap();
    s.execute("branch.list", &json!({})).unwrap();
    assert!(s.docs[0].is_dirty(), "a real comment edit on a branch tab must dirty the main file");

    // Saving persists both the edit and carried read receipt and clears dirty.
    s.execute("file.save", &json!({})).unwrap();
    assert!(!s.docs[0].is_dirty() && !s.docs[1].is_dirty());
    let persisted = figcraft_format::load_file_with_versions(std::path::Path::new(&path)).unwrap();
    let saved_comment = persisted.branches[0].head.comment(c).unwrap();
    assert!(saved_comment.resolved && !saved_comment.is_unread("You"));

    // Saving a version on the branch tab must still mark the main file dirty.
    s.execute("file.saveVersion", &json!({"name": "Branch checkpoint"})).unwrap();
    s.execute("branch.list", &json!({})).unwrap();
    assert!(s.docs[0].is_dirty(), "a version saved on a branch tab must dirty the main file");

    // After saving again, reading/unreading on the branch tab still lets main close without prompt.
    s.execute("file.save", &json!({})).unwrap();
    s.execute("comment.markRead", &json!({"id": c, "read": false})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    assert!(!s.docs[0].is_dirty());
    assert!(s.execute("file.close", &json!({"index": 0})).is_ok(), "main closes cleanly without force");
    let _ = std::fs::remove_dir_all(&dir);
}
