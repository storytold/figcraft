//! The Find and replace window's results list, driven through egui headless: stepping selects each
//! match in turn, Replace changes only the picked results in one undo step, and the list works by
//! keyboard (Tab to a row, Enter steps to it, Space on its box picks it).

use egui::{Event, Key, Modifiers};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::a11y::focused_name;
use crate::dialogs::{FindUi, replace_picked, search, step_to};
use crate::layers_drag_tests::Ui;

fn press(u: &mut Ui, key: Key, modifiers: Modifiers) {
    u.frame(vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
    ]);
}

/// Five text layers that match "cat", the window open with their results listed.
fn five() -> (Ui, Vec<NodeId>) {
    let mut s = Session::new();
    let ids = (0..5)
        .map(|k| NodeId(s.execute("text.create", &json!({"text": format!("cat {k}"), "x": 0, "y": k * 40})).unwrap()["id"].as_u64().unwrap()))
        .collect();
    let mut u = Ui::new(s);
    let mut f = FindUi { find: "cat".into(), ..Default::default() };
    search(&mut u.app, &mut f, false);
    u.app.ui.find = Some(f);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    (u, ids)
}

fn chars(u: &Ui, i: NodeId) -> String {
    u.app.session.doc().unwrap().node(i).unwrap().kind.text().unwrap().characters.clone()
}

fn selection(u: &Ui) -> Vec<NodeId> {
    u.app.session.ds().unwrap().selection.clone()
}

#[test]
fn stepping_selects_each_match_and_replace_changes_only_the_picked_ones() {
    let (mut u, ids) = five();
    let mut f = u.app.ui.find.clone().unwrap();
    assert_eq!(f.results.iter().map(|r| r.id).collect::<Vec<_>>(), ids);
    for (k, i) in ids.iter().enumerate() {
        step_to(&mut u.app, &mut f, k);
        assert_eq!(selection(&u), vec![*i], "step {k} selects its match alone");
    }
    let picked = vec![ids[1], ids[3]];
    f.picked = picked.clone();
    f.replace = "dog".into();
    replace_picked(&mut u.app, &mut f);
    for i in &ids {
        assert_eq!(chars(&u, *i).starts_with("dog"), picked.contains(i), "{i:?}");
    }
    assert!(f.picked_text().is_empty(), "the replaced results no longer match by their text");
    u.app.session.undo().unwrap();
    assert!(ids.iter().all(|i| chars(&u, *i).starts_with("cat")), "one undo step restores both");
}

#[test]
fn the_results_list_works_by_keyboard() {
    let (mut u, ids) = five();
    let row = {
        let r = &u.app.ui.find.as_ref().unwrap().results[2];
        format!("{} · {}", r.text, r.page_name)
    };
    for _ in 0..200 {
        if focused_name(&u.ctx) == row {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(focused_name(&u.ctx), row, "Tab reaches the third result");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(selection(&u), vec![ids[2]], "Enter steps to the result");
    assert_eq!(u.app.ui.find.as_ref().unwrap().current, Some(2));
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    press(&mut u, Key::Space, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.ui.find.as_ref().unwrap().picked, vec![ids[2]], "Space on the row's box picks it");
}
