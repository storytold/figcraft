//! Layers panel behaviour suite (the gestures), written from the public documentation of design
//! tools and driven through egui headless: clicking, Shift ranges and Cmd/Ctrl toggles, expanding
//! and collapsing, sweeping across the eyes and padlocks, renaming several layers, and the pages
//! list (dragging pages, dividers). Rows the documentation is silent on say so and pin today's
//! behaviour. What the gestures do to the document is in the engine's `panels_behaviour_tests`.

use std::sync::{Arc, Mutex};

use egui::{Event, Id, Modifiers, Pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::Services;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

const SHIFT: Modifiers = Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: false };
const CMD: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };
const ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: false };

/// A click at `p` with `m` held, then a pause (so the next click is no double click).
fn click(u: &mut Ui, p: Pos2, m: Modifiers) {
    let button = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(p)], m);
    u.frame_with(vec![button(true)], m);
    u.frame_with(vec![button(false)], m);
    for _ in 0..30 {
        u.frame(vec![]);
    }
}

fn rect(s: &mut Session, name: &str, x: f64, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": x, "y": 0, "width": 20, "height": 20, "props": {"name": name}});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id(s.execute("shape.rectangle", &p).unwrap())
}

/// Four rectangles `a`…`d` on the page (`d` on top: the panel's first row).
fn four() -> (Ui, [NodeId; 4]) {
    let mut s = Session::new();
    let ids = ["a", "b", "c", "d"].map(|n| rect(&mut s, n, 0.0, None));
    s.execute("select.none", &json!({})).unwrap();
    (Ui::new(s), ids)
}

fn sorted(mut v: Vec<NodeId>) -> Vec<NodeId> {
    v.sort();
    v
}

#[test]
fn selected_hierarchies_have_continuous_rounded_backgrounds() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"name": "Selected frame"})).unwrap());
    let child = rect(&mut s, "child", 0.0, Some(frame));
    let group = id(s.execute("object.group", &json!({"ids": [child]})).unwrap());
    rect(&mut s, "sibling", 30.0, Some(frame));
    let other = id(s.execute("frame.create", &json!({"name": "Other frame"})).unwrap());
    rect(&mut s, "other child", 0.0, Some(other));
    s.execute("select.set", &json!({"ids": [frame, group, other]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([frame, group, other]);
    let selected_rows = [frame, group, other].map(|id| u.row_at(id));
    let out = u.frame_output(vec![Event::PointerGone]);
    let t = crate::theme::Tokens::get(&u.ctx);
    for pos in selected_rows {
        let rect_at = |fill| {
            out.shapes.iter().enumerate().find_map(|(i, s)| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(pos) => Some(i),
                _ => None,
            })
        };
        let background = rect_at(t.selected_row_child).expect("the selected row belongs to the hierarchy background");
        let highlight = rect_at(t.selected_row).expect("each selected frame or group has its own highlight");
        assert!(highlight > background, "the selected highlight is painted above the hierarchy background");
    }
    let backgrounds: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == t.selected_row_child => Some(r),
            _ => None,
        })
        .collect();
    // Other frame + child, then selected frame + sibling + selected group + child.
    assert_eq!(backgrounds.len(), 6);
    for band in [&backgrounds[..2], &backgrounds[2..]] {
        assert_eq!(band.first().unwrap().corner_radius.nw, 5);
        assert_eq!(band.last().unwrap().corner_radius.sw, 5);
        for pair in band.windows(2) {
            assert_eq!(pair[0].rect.bottom(), pair[1].rect.top(), "the highlight fills the inter-row spacing");
            assert_eq!(pair[0].corner_radius.sw, 0, "no rounded seams inside the hierarchy");
            assert_eq!(pair[1].corner_radius.nw, 0, "a selected nested group stays in the same block");
        }
    }
    assert!(backgrounds[1].rect.bottom() < backgrounds[2].rect.top(), "separate selected hierarchies stay separate");
    // A collapsed frame and a filtered leaf each have all four corners rounded.
    u.app.ui.expanded.clear();
    let out = u.frame_output(vec![]);
    let collapsed: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Rect(r) if r.fill == t.selected_row_child => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(collapsed.len(), 2);
    assert!(collapsed.iter().all(|r| r.corner_radius == egui::CornerRadius::same(5)));
    u.app.ui.layer_filter = "child".into();
    let out = u.frame_output(vec![]);
    assert!(out.shapes.iter().any(|s| matches!(&s.shape,
        egui::Shape::Rect(r) if r.fill == t.selected_row_child && r.corner_radius.sw == 5
    )));
}

#[test]
fn selected_hierarchy_keeps_square_seams_when_scrolled() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"name": "Long hierarchy"})).unwrap());
    for i in 0..70 {
        rect(&mut s, &format!("Child {i}"), 0.0, Some(frame));
    }
    s.execute("select.set", &json!({"ids": [frame]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(frame);
    let fill = crate::theme::Tokens::get(&u.ctx).selected_row_child;
    let corners = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == fill && r.rect.intersects(s.clip_rect) => Some(r.corner_radius),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let wheel = |y| Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, y),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    u.frame(vec![Event::PointerMoved(egui::pos2(150.0, 500.0)), wheel(-700.0)]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let middle = corners(&u.frame_output(vec![]));
    assert!(!middle.is_empty());
    assert!(middle.iter().all(|c| *c == egui::CornerRadius::ZERO), "viewport edges inside a subtree are square seams");
    u.frame(vec![wheel(-10000.0)]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let end = corners(&u.frame_output(vec![]));
    assert_eq!(end.first().unwrap().nw, 0, "the hierarchy starts above the viewport");
    assert_eq!(end.last().unwrap().sw, 5, "the hierarchy's real end stays rounded");
}

#[test]
fn clicking_rows_selects_by_the_documented_rules() {
    let (mut u, [a, b, c, d]) = four();
    let rows = [a, b, c, d].map(|i| u.row_at(i));
    let [ra, rb, rc, rd] = rows;
    // (row, modifiers, selection after, derivation)
    let steps: [(Pos2, Modifiers, Vec<NodeId>, &str); 5] = [
        (rc, Modifiers::NONE, vec![c], "a click on a layer's row selects it (on the canvas too)"),
        (ra, SHIFT, vec![a, b, c], "Shift-click selects every row between the first and the last"),
        (rd, CMD, vec![a, b, c, d], "Cmd/Ctrl-click adds a row that isn't next to the others"),
        (rb, CMD, vec![a, c, d], "silent: Cmd/Ctrl-click on a selected row takes it out (pinned)"),
        (rb, Modifiers::NONE, vec![b], "a plain click selects only that row"),
    ];
    for (p, m, after, why) in steps {
        click(&mut u, p, m);
        assert_eq!(sorted(u.app.session.selection()), sorted(after), "{why}");
    }
}

#[test]
fn expanding_collapsing_and_revealing() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "F"})).unwrap());
    let inner = rect(&mut s, "inner", 10.0, Some(f));
    let g = id(s.execute("object.group", &json!({"ids": [inner]})).unwrap());
    let h = id(s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 100, "height": 100, "name": "H"})).unwrap());
    rect(&mut s, "h1", 10.0, Some(h));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.clear();
    u.frame(vec![]);
    // Alt-click on a disclosure arrow opens everything inside (silent, pinned); again closes it.
    let row = u.row_at(f);
    // The arrow sits at the row's left, after the panel's inset.
    let arrow = Pos2::new(74.0, row.y);
    click(&mut u, arrow, ALT);
    assert!(u.app.ui.expanded.contains(&f) && u.app.ui.expanded.contains(&g), "silent: Alt-click on an arrow expands every layer inside (pinned)");
    click(&mut u, arrow, ALT);
    assert!(!u.app.ui.expanded.contains(&f) && !u.app.ui.expanded.contains(&g), "silent: Alt-click again collapses them all (pinned)");
    // Selecting on the canvas opens the rows down to the layer (silent, pinned).
    u.app.run("select.set", json!({"ids": [inner]}));
    u.frame(vec![]);
    assert!(
        u.app.ui.expanded.contains(&f) && u.app.ui.expanded.contains(&g),
        "silent: a layer selected on the canvas is revealed in the panel (pinned)"
    );
    // Collapse layers: everything closes except the way to the selection.
    u.app.ui.expanded.insert(h);
    u.app.run("layers.collapseAll", json!({}));
    u.frame(vec![]);
    assert!(!u.app.ui.expanded.contains(&h), "Collapse layers closes the expanded layers");
    assert!(u.app.ui.expanded.contains(&f) && u.app.ui.expanded.contains(&g), "the selected layer's rows stay open");
    u.app.run("select.none", json!({}));
    u.app.run("layers.collapseAll", json!({}));
    u.frame(vec![]);
    assert!(u.app.ui.expanded.is_empty(), "with nothing selected every layer collapses");
}

#[test]
fn sweeping_across_eyes_and_padlocks_sets_several_layers() {
    let (mut u, [a, b, c, d]) = four();
    // The eye and padlock are at the row's right end (the left panel spans 56…296).
    let (eye, padlock) = (272.0, 250.0);
    let (rd, rb) = (u.row_at(d), u.row_at(b));
    let steps = u.app.session.undo_depth().0;
    let from = Pos2::new(eye, rd.y);
    u.frame(vec![Event::PointerMoved(from)]);
    u.drag_to(from, Pos2::new(eye, rb.y));
    u.button(Pos2::new(eye, rb.y), false);
    let doc = u.app.session.doc().unwrap();
    let hidden: Vec<bool> = [a, b, c, d].iter().map(|i| !doc.node(*i).unwrap().visible).collect();
    assert_eq!(hidden, [false, true, true, true], "dragging across the eyes hides every layer passed");
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "silent: one undo step for the sweep (pinned)");
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let from = Pos2::new(padlock, rd.y);
    u.frame(vec![Event::PointerMoved(from)]);
    u.drag_to(from, Pos2::new(padlock, rb.y));
    u.button(Pos2::new(padlock, rb.y), false);
    let doc = u.app.session.doc().unwrap();
    let locked: Vec<bool> = [a, b, c, d].iter().map(|i| doc.node(*i).unwrap().locked).collect();
    assert_eq!(locked, [false, true, true, true], "dragging across the padlocks locks every layer passed");
    // A plain click on an eye still toggles one layer.
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let ra = u.row_at(a);
    click(&mut u, Pos2::new(eye, ra.y), Modifiers::NONE);
    assert!(!u.app.session.doc().unwrap().node(a).unwrap().visible, "a click on the eye hides that layer");
}

#[test]
fn the_padlock_of_a_layer_in_a_locked_frame_is_inert() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"name": "Locked frame"})).unwrap());
    let child = rect(&mut s, "child", 0.0, Some(frame));
    s.execute("select.none", &json!({})).unwrap();
    s.execute("object.toggleLock", &json!({"ids": [frame], "locked": true})).unwrap();
    let mut u = Ui::new(s);
    // Selecting the child reveals its row; then the selection goes away.
    u.app.run("select.set", json!({"ids": [child]}));
    u.frame(vec![]);
    u.app.run("select.none", json!({}));
    u.frame(vec![]);
    let steps = u.app.session.undo_depth();
    let r = u.row_at(child);
    // The padlock column (see the sweep test above).
    click(&mut u, Pos2::new(250.0, r.y), Modifiers::NONE);
    assert!(!u.app.session.doc().unwrap().node(child).unwrap().locked, "the child's padlock doesn't lock it");
    assert_eq!(u.app.session.undo_depth(), steps, "and adds no undo step");
}

#[test]
fn a_padlock_sweep_skips_the_children_of_a_locked_frame() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"name": "Locked frame"})).unwrap());
    let c1 = rect(&mut s, "child 1", 0.0, Some(frame));
    let c2 = rect(&mut s, "child 2", 20.0, Some(frame));
    let sibling = rect(&mut s, "sibling", 40.0, None);
    s.execute("select.none", &json!({})).unwrap();
    s.execute("object.toggleLock", &json!({"ids": [frame], "locked": true})).unwrap();
    let mut u = Ui::new(s);
    // Selecting a child reveals the frame's rows; then the selection goes away.
    u.app.run("select.set", json!({"ids": [c1]}));
    u.frame(vec![]);
    u.app.run("select.none", json!({}));
    u.frame(vec![]);
    let padlock = 250.0;
    let (rs, rc) = (u.row_at(sibling), u.row_at(c1));
    let from = Pos2::new(padlock, rs.y);
    u.frame(vec![Event::PointerMoved(from)]);
    u.drag_to(from, Pos2::new(padlock, rc.y));
    u.button(Pos2::new(padlock, rc.y), false);
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(sibling).unwrap().locked, "the sibling is locked by the sweep");
    assert!(!doc.node(c1).unwrap().locked, "a child of a locked frame keeps its own flag");
    assert!(!doc.node(c2).unwrap().locked, "so does the other child");
}

#[test]
fn renaming_several_layers_opens_the_rename_dialog() {
    let (mut u, [a, b, c, _d]) = four();
    // Cmd/Ctrl+R (F2, the context menu's Rename) with several layers selected.
    u.app.run("select.set", json!({"ids": [c, a, b]}));
    u.app.run("object.rename", json!({}));
    u.frame(vec![]);
    let dialog = u.app.ui.batch_rename.clone().expect("the Rename layers dialog opens for several layers");
    assert_eq!(dialog.ids, [a, b, c], "silent: the layers are numbered in stacking order, bottom first (pinned)");
    assert_eq!(u.app.ui.rename, None, "no single row is renamed in place");
    // Match empty: Rename to renames the whole name; Number up counts up.
    let mut d = dialog.clone();
    d.to = "Icon $n".into();
    u.app.ui.batch_rename = Some(d.clone());
    u.frame(vec![]);
    u.app.run("object.batchRename", crate::dialogs::batch_rename_params(&d));
    let doc = u.app.session.doc().unwrap();
    let names: Vec<&str> = [a, b, c].iter().map(|i| doc.node(*i).unwrap().name.as_str()).collect();
    assert_eq!(names, ["Icon 1", "Icon 2", "Icon 3"], "Rename to with Number up");
    // With a match, only the matched part changes.
    d.find = "Icon".into();
    d.to = "Logo".into();
    u.app.run("object.batchRename", crate::dialogs::batch_rename_params(&d));
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().name, "Logo 1", "a match replaces only that part");
    // Escape closes the dialog; one layer still renames in its row.
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(u.app.ui.batch_rename.is_none(), "Escape closes the dialog");
    u.app.run("select.set", json!({"ids": [a]}));
    u.app.run("object.rename", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.ui.rename.map(|r| r.id), Some(a), "a single layer renames in its row");
    assert!(u.app.ui.batch_rename.is_none());
}

/// The middle of page `page`'s row in the pages list, found by clicking down the list from page
/// `back` (each click opens the page under it); `back` is open again afterwards.
fn page_row(u: &mut Ui, page: NodeId, back: NodeId) -> Pos2 {
    u.app.session.execute("page.select", &json!({"id": back})).unwrap();
    u.frame(vec![]);
    for y in (90..400).step_by(4) {
        let p = Pos2::new(150.0, y as f32);
        u.button(p, true);
        u.button(p, false);
        u.app.ui.rename_page = None;
        if u.app.session.page().unwrap() == page {
            u.app.session.execute("page.select", &json!({"id": back})).unwrap();
            for _ in 0..30 {
                u.frame(vec![]);
            }
            // Rows are 32 high: aim at the middle.
            return p + egui::vec2(0.0, 12.0);
        }
    }
    panic!("no row for page {page:?}");
}

#[test]
fn pages_search_button_opens_the_filter_and_escape_clears_it() {
    let s = Session::new();
    let _ = s.page().unwrap();
    let mut u = Ui::new(s);

    // The search icon in the Pages header opens the page-name field, not Find and Replace.
    click(&mut u, Pos2::new(246.0, 124.0), Modifiers::NONE);
    assert!(u.app.ui.page_search, "the Pages search is open");
    assert!(u.app.ui.find.is_none(), "page search does not open Find and Replace");
    u.frame(vec![Event::Text("COMPON".into())]);
    assert_eq!(u.app.ui.page_filter, "COMPON", "typing can start immediately");
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(!u.app.ui.page_search, "Escape closes page search");
    assert!(u.app.ui.page_filter.is_empty(), "Escape clears the filter");
}

#[test]
fn pages_search_leaves_escape_to_the_canvas_when_the_field_is_unfocused() {
    let mut s = Session::new();
    let r = rect(&mut s, "r", 0.0, None);
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.page_search = true;
    u.app.ui.page_filter = "COMPON".into();
    u.frame(vec![]);

    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);

    assert!(u.app.session.selection().is_empty(), "Escape deselects on the canvas");
    assert!(u.app.ui.page_search, "the page search stays open");
    assert_eq!(u.app.ui.page_filter, "COMPON", "and keeps its filter");
}

#[test]
fn escape_in_the_pages_search_does_not_reach_the_canvas() {
    let mut s = Session::new();
    let r = rect(&mut s, "r", 0.0, None);
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    click(&mut u, Pos2::new(246.0, 124.0), Modifiers::NONE);
    assert!(u.app.ui.page_search);
    u.frame(vec![Event::Text("x".into())]);
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(!u.app.ui.page_search, "Escape closes the page search");
    assert_eq!(u.app.session.selection(), vec![r], "and leaves the selection alone");
}

#[test]
fn pages_search_filters_page_names_case_insensitively() {
    let mut s = Session::new();
    let _overview = s.page().unwrap();
    let components = id(s.execute("page.add", &json!({"name": "Components"})).unwrap());
    let library = id(s.execute("page.add", &json!({"name": "Library"})).unwrap());
    s.execute("page.select", &json!({"id": library})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.page_search = true;
    u.app.ui.page_filter = "COMPON".into();
    let shapes = u.frame_output(vec![]).shapes;
    let text = crate::live_tests::texts(&crate::live_tests::flat(&shapes));
    assert!(text.iter().any(|(label, _, _)| label == "Components"), "the matching page remains visible");
    assert!(!text.iter().any(|(label, _, _)| label == "Library"), "nonmatching pages are filtered out");

    // Search leaves only Components; the active page starts as Library.
    for y in (150..400).step_by(4) {
        let p = Pos2::new(150.0, y as f32);
        u.button(p, true);
        u.button(p, false);
        if u.app.session.page().unwrap() == components {
            break;
        }
    }
    assert_eq!(u.app.session.page().unwrap(), components, "matching is case-insensitive and opens the named page");
}

#[test]
fn pages_drag_to_reorder_and_dividers_open_nothing() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    let p3 = id(s.execute("page.add", &json!({})).unwrap());
    s.execute("page.select", &json!({"id": p1})).unwrap();
    let mut u = Ui::new(s);
    let (r1, r3) = (page_row(&mut u, p1, p2), page_row(&mut u, p3, p2));
    u.drag_to(r3, r1 - egui::vec2(0.0, 10.0));
    u.button(r1 - egui::vec2(0.0, 10.0), false);
    assert_eq!(u.app.session.doc().unwrap().pages, [p3, p1, p2], "a page dragged up the list moves there");
    // A divider between two pages: a line that opens nothing.
    let div = id(u.app.session.execute("page.add", &json!({"name": "-"})).unwrap());
    u.app.session.execute("page.move", &json!({"id": div, "index": 1})).unwrap();
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let (top, below) = (page_row(&mut u, p3, p2), page_row(&mut u, p1, p2));
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    u.frame(vec![]);
    let mid = Pos2::new(top.x, (top.y + below.y) / 2.0);
    click(&mut u, mid, Modifiers::NONE);
    assert_eq!(u.app.session.page().unwrap(), p1, "clicking a divider opens nothing");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// The page opened by a click on each spot from just under the pages header down to `to`.
fn pages_down_to(u: &mut Ui, to: f32) -> Vec<NodeId> {
    let mut opened = Vec::new();
    for y in (190..to as i32).step_by(8) {
        click(u, Pos2::new(150.0, y as f32), Modifiers::NONE);
        opened.push(u.app.session.page().unwrap());
    }
    opened
}

/// Asserts a 60-page list scrolls with the wheel to its last page, past its first pages.
#[test]
fn a_long_pages_list_scrolls_and_leaves_room_for_the_layers() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let rect = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    for _ in 0..59 {
        s.execute("page.add", &json!({})).unwrap();
    }
    let pages = s.doc().unwrap().pages.clone();
    let last = *pages.last().unwrap();
    s.execute("page.select", &json!({"id": first})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    // The layers list stays on screen under 60 pages.
    let layer = u.row_at(rect);
    // The wheel over the pages list scrolls it to its last page.
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        modifiers: Default::default(),
    };
    for _ in 0..10 {
        u.frame(vec![Event::PointerMoved(Pos2::new(150.0, 200.0)), wheel.clone()]);
    }
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let opened = pages_down_to(&mut u, layer.y - 60.0);
    assert!(opened.contains(&last), "the last page can be reached");
    let top = pages.iter().position(|p| Some(p) == opened.first()).unwrap();
    assert!(top > 30, "the list scrolled past its first pages (top row: page {top})");
}

#[test]
fn a_page_dropped_below_the_pages_list_stays_where_it_was() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let rect = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    let second = id(s.execute("page.add", &json!({})).unwrap());
    for _ in 0..58 {
        s.execute("page.add", &json!({})).unwrap();
    }
    let pages = s.doc().unwrap().pages.clone();
    s.execute("page.select", &json!({"id": first})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let (row, layer) = (page_row(&mut u, second, first), u.row_at(rect));
    // Released over the layers, where pages scrolled out of view would be: no page row is there.
    u.drag_to(row, layer);
    u.button(layer, false);
    assert_eq!(u.app.session.doc().unwrap().pages, pages, "the pages keep their order");
}

/// A double click at `p`, with the screen reader tree checked on every frame: the platform adapter
/// (UI Automation on Windows) aborts the app when the focused node isn't in the tree.
fn double_click_checking_focus(u: &mut Ui, p: Pos2) {
    for _ in 0..30 {
        u.frame(vec![Event::PointerMoved(p)]);
    }
    let presses = [true, false, true, false].into_iter().map(Some);
    for (k, pressed) in presses.chain(std::iter::repeat_n(None, 30)).enumerate() {
        let events =
            pressed.map(|pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        let out = u.frame_output(events.into_iter().collect());
        let tree = out.platform_output.accesskit_update.expect("an AccessKit update");
        assert!(tree.nodes.iter().any(|(i, _)| *i == tree.focus), "frame {k}: the focused node {:?} isn't in the tree", tree.focus);
    }
}

/// Asserts double-clicking a page selects and renames it, with the keyboard in its name
/// field for the screen-reader tree.
#[test]
fn double_clicking_a_page_renames_it_with_the_focus_in_the_screen_reader_tree() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    let mut u = Ui::new(s);
    let (r1, r2) = (page_row(&mut u, p1, p2), page_row(&mut u, p2, p1));
    u.ctx.enable_accesskit();
    // Another page: the first click opens it, the second renames it.
    double_click_checking_focus(&mut u, r2);
    assert_eq!(u.app.session.page().unwrap(), p2);
    assert_eq!(u.app.ui.rename_page.as_ref().map(|r| r.0), Some(p2), "a double click renames the page");
    assert!(u.ctx.memory(|m| m.has_focus(Id::unique(("pagename", p2)).with("te"))), "with the keyboard in its name");
    // The page that's open.
    u.app.ui.rename_page = None;
    u.ctx.memory_mut(|m| m.surrender_focus(Id::unique(("pagename", p2)).with("te")));
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    for _ in 0..30 {
        u.frame(vec![]);
    }
    double_click_checking_focus(&mut u, r1);
    assert_eq!(u.app.ui.rename_page.as_ref().map(|r| r.0), Some(p1));
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// A press of `key` in the frame that's next, then a few frames to settle.
fn press_page_field_key(u: &mut Ui, key: egui::Key) {
    u.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    for _ in 0..5 {
        u.frame(vec![]);
    }
}

/// Asserts a click on the name of page `page`, away from page `other`, opens it and starts no
/// rename: the pages list is back to plain rows however the last rename ended.
fn assert_clicking_page_opens_it(u: &mut Ui, page: NodeId, other: NodeId, row: Pos2) {
    assert!(u.app.ui.rename_page.is_none(), "the rename is over");
    u.app.session.execute("page.select", &json!({"id": other})).unwrap();
    for _ in 0..30 {
        u.frame(vec![Event::PointerMoved(row)]);
    }
    u.button(row, true);
    u.button(row, false);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.page().unwrap(), page, "the click opens the page");
    assert!(!u.ctx.memory(|m| m.has_focus(Id::unique(("pagename", page)).with("te"))), "and doesn't edit its name");
}

/// Asserts a page's row is a plain row after a rename that was cancelled, committed unchanged or
/// committed with a new name: a click on its name opens the page rather than editing the name.
#[test]
fn a_finished_page_rename_leaves_a_row_that_a_click_opens() {
    for (key, text) in [(egui::Key::Escape, None), (egui::Key::Enter, None), (egui::Key::Enter, Some("Renamed"))] {
        let mut s = Session::new();
        let p1 = s.page().unwrap();
        let p2 = id(s.execute("page.add", &json!({})).unwrap());
        let mut u = Ui::new(s);
        let r2 = page_row(&mut u, p2, p1);
        u.ctx.enable_accesskit();
        double_click_checking_focus(&mut u, r2);
        assert_eq!(u.app.ui.rename_page.as_ref().map(|r| r.0), Some(p2), "a double click renames the page");
        if let Some(text) = text {
            u.frame(vec![Event::Text(text.into())]);
        }
        press_page_field_key(&mut u, key);
        assert_clicking_page_opens_it(&mut u, p2, p1, r2);
    }
}

/// Asserts the row's Rename page puts the keyboard in the name, and a name typed there is kept.
#[test]
fn the_page_menus_rename_starts_with_the_keyboard_in_the_name() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    let mut u = Ui::new(s);
    let r2 = page_row(&mut u, p2, p1);
    u.frame(vec![
        Event::PointerMoved(r2),
        Event::PointerButton { pos: r2, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![Event::PointerButton { pos: r2, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
    let shapes: Vec<egui::Shape> = u.frame_output(vec![]).shapes.into_iter().map(|c| c.shape).collect();
    let item = crate::live_tests::text_center(&shapes, "Rename page");
    u.frame(vec![Event::PointerMoved(item)]);
    u.button(item, true);
    u.button(item, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.rename_page.as_ref().map(|r| r.0), Some(p2), "the menu renames the page");
    assert!(u.ctx.memory(|m| m.has_focus(Id::unique(("pagename", p2)).with("te"))), "with the keyboard in its name");
    u.frame(vec![Event::Text("Renamed".into())]);
    press_page_field_key(&mut u, egui::Key::Enter);
    assert_eq!(u.app.session.doc().unwrap().node(p2).map(|n| n.name.clone()).as_deref(), Some("Renamed"));
    assert_clicking_page_opens_it(&mut u, p2, p1, r2);
}

/// Right-clicks `at` in the pages list and returns the menu's "Set as opening page" item, if shown.
fn opening_item(u: &mut Ui, at: Pos2) -> Option<Pos2> {
    u.frame(vec![
        Event::PointerMoved(at),
        Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
    let shapes: Vec<egui::Shape> = u.frame_output(vec![]).shapes.into_iter().map(|c| c.shape).collect();
    crate::live_tests::has_text(&shapes, "Set as opening page").then(|| crate::live_tests::text_center(&shapes, "Set as opening page"))
}

/// The pages list's menu offers "Set as opening page" on a page and not on a divider, and using it
/// writes the document's opening page without moving the viewer's own page (#1817).
#[test]
fn the_page_menu_sets_the_opening_page_and_not_on_dividers() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    let div = id(s.execute("page.add", &json!({"name": "-"})).unwrap());
    s.execute("page.move", &json!({"id": div, "index": 1})).unwrap();
    s.execute("page.select", &json!({"id": p1})).unwrap();
    let mut u = Ui::new(s);
    let (r1, r2) = (page_row(&mut u, p1, p2), page_row(&mut u, p2, p1));
    let mid = Pos2::new(r1.x, (r1.y + r2.y) / 2.0);
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    u.frame(vec![]);
    assert_eq!(opening_item(&mut u, mid), None, "a divider has no such item");
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let item = opening_item(&mut u, r2).expect("a page has the item (and its menu is open)");
    assert_ne!(u.app.session.doc().unwrap().current_page, Some(p2), "not the opening page yet");
    u.frame(vec![Event::PointerMoved(item)]);
    u.button(item, true);
    u.button(item, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.doc().unwrap().current_page, Some(p2), "the document's opening page is the clicked page");
    assert_eq!(u.app.session.page().unwrap(), p1, "the viewer's own page stays");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// The pages list's menu marks a page for board stickers (`library.setStickers`), and unmarks it.
#[test]
fn the_page_menu_offers_a_pages_components_as_board_stickers() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    s.execute("page.select", &json!({"id": p1})).unwrap();
    let mut u = Ui::new(s);
    let r2 = page_row(&mut u, p2, p1);
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    u.frame(vec![]);
    let marked = |u: &Ui| u.app.session.doc().unwrap().libraries.stickers.pages.contains(&p2);
    for want in [true, false] {
        u.frame(vec![
            Event::PointerMoved(r2),
            Event::PointerButton { pos: r2, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
        ]);
        u.frame(vec![Event::PointerButton { pos: r2, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
        let shapes: Vec<egui::Shape> = u.frame_output(vec![]).shapes.into_iter().map(|c| c.shape).collect();
        // The item's label follows its check (or the room for one).
        let item = crate::live_tests::texts(&shapes)
            .into_iter()
            .find(|(t, ..)| t.ends_with(" Offer as board stickers"))
            .map(|(_, p, size)| p + size / 2.0)
            .expect("the page's menu offers it");
        u.frame(vec![Event::PointerMoved(item)]);
        u.button(item, true);
        u.button(item, false);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert_eq!(marked(&u), want);
    }
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// The publish form's "Offer every component as a board sticker" makes the file a sticker library,
/// but not while it is inspected: Developer Mode edits nothing.
#[test]
fn the_publish_forms_sticker_library_option_edits_only_in_design() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    let sticker_library = |u: &Ui| u.app.session.doc().unwrap().libraries.stickers.library;
    for (tab, want) in [(crate::RightTab::Inspect, false), (crate::RightTab::Design, true)] {
        u.app.ui.right_tab = tab;
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        // The label's start: the checkbox row is narrower than the label.
        let at = crate::live_tests::texts(&shapes)
            .into_iter()
            .find(|(t, ..)| t == "Offer every component as a board sticker")
            .map(|(_, p, size)| p + egui::vec2(8.0, size.y / 2.0))
            .expect("the publish form offers it");
        u.frame(vec![Event::PointerMoved(at)]);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
        assert_eq!(sticker_library(&u), want);
    }
}

/// Right-clicks `at` in the pages list and returns the menu's "Copy link to page" item, if shown.
fn copy_link_item(u: &mut Ui, at: Pos2) -> Option<Pos2> {
    u.frame(vec![
        Event::PointerMoved(at),
        Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE }]);
    let shapes: Vec<egui::Shape> = u.frame_output(vec![]).shapes.into_iter().map(|c| c.shape).collect();
    crate::live_tests::has_text(&shapes, "Copy link to page").then(|| crate::live_tests::text_center(&shapes, "Copy link to page"))
}

/// The pages list's menu offers "Copy link to page" on a page and not on a divider, and using it
/// copies the page's node link to the clipboard and shows a toast without moving the viewer's page (#2379).
#[test]
fn the_page_menu_copies_link_to_page_and_not_on_dividers() {
    let mut s = Session::new();
    let p1 = s.page().unwrap();
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    let div = id(s.execute("page.add", &json!({"name": "-"})).unwrap());
    s.execute("page.move", &json!({"id": div, "index": 1})).unwrap();
    s.execute("page.select", &json!({"id": p1})).unwrap();
    let mut u = Ui::new(s);
    let copied = Arc::new(Mutex::new(Vec::new()));
    struct Clip(Arc<Mutex<Vec<String>>>);
    impl Services for Clip {
        fn clipboard_set_text(&mut self, s: &str) {
            self.0.lock().unwrap().push(s.to_string());
        }
    }
    u.app.services = Box::new(Clip(copied.clone()));
    let (r1, r2) = (page_row(&mut u, p1, p2), page_row(&mut u, p2, p1));
    let mid = Pos2::new(r1.x, (r1.y + r2.y) / 2.0);
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    u.frame(vec![]);

    // A divider has no "Copy link to page" menu item.
    assert_eq!(copy_link_item(&mut u, mid), None, "a divider has no such item");
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    for _ in 0..5 {
        u.frame(vec![]);
    }

    // A normal page has "Copy link to page".
    let item = copy_link_item(&mut u, r2).expect("a page has the item (and its menu is open)");
    u.frame(vec![Event::PointerMoved(item)]);
    u.button(item, true);
    u.button(item, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }

    // Checks:
    // 1. Link format is `figcraft://node/<p2_id>`
    assert_eq!(*copied.lock().unwrap(), vec![format!("figcraft://node/{}", p2.0)]);
    // 2. Toast "Link copied" is shown
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
    // 3. Document opening page and viewer's current page are unaffected
    assert_ne!(u.app.session.doc().unwrap().current_page, Some(p2));
    assert_eq!(u.app.session.page().unwrap(), p1);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

/// The y of the line between the pages and the layers, above the layers' row at `layer` (found by
/// the resize cursor it shows when hovered).
fn pages_edge_at(u: &mut Ui, layer: f32) -> f32 {
    let hits: Vec<f32> = ((layer - 120.0) as i32..layer as i32)
        .map(|y| y as f32)
        .filter(|y| u.frame_output(vec![Event::PointerMoved(Pos2::new(150.0, *y))]).platform_output.cursor_icon == egui::CursorIcon::ResizeVertical)
        .collect();
    assert!(!hits.is_empty(), "no edge above {layer}");
    (hits[0] + hits[hits.len() - 1]) / 2.0
}

#[test]
fn the_line_between_pages_and_layers_drags_to_size_the_pages_list() {
    let mut s = Session::new();
    let rect = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    for _ in 0..59 {
        s.execute("page.add", &json!({})).unwrap();
    }
    let first = s.doc().unwrap().pages[0];
    s.execute("page.select", &json!({"id": first})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let before = u.row_at(rect).y;
    let edge = pages_edge_at(&mut u, before);
    // A drag down by 150 px makes the pages list taller and moves the layers down with it.
    let at = |dy: f32| Pos2::new(150.0, edge + dy);
    let button = |p, pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(at(0.0))]);
    u.frame(vec![button(at(0.0), true)]);
    for k in 1..=15 {
        u.frame(vec![Event::PointerMoved(at(10.0 * k as f32))]);
    }
    u.frame(vec![button(at(150.0), false)]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let after = u.row_at(rect).y;
    assert!((after - before - 150.0).abs() < 3.0, "the layers moved from {before} to {after}");
    // The height is kept for the next start.
    let kept = u.app.session.prefs.pages_height.expect("kept in the preferences");
    let mut next = Session::new();
    next.prefs = u.app.session.prefs.clone();
    assert_eq!(crate::FigApp::new(next, Box::new(crate::NoServices)).ui.pages_height, Some(kept));
    // A double-click puts back the default.
    let edge = pages_edge_at(&mut u, after);
    let p = Pos2::new(150.0, edge);
    u.frame(vec![Event::PointerMoved(p)]);
    for _ in 0..2 {
        u.frame(vec![button(p, true)]);
        u.frame(vec![button(p, false)]);
    }
    for _ in 0..30 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.prefs.pages_height, None);
    assert!((u.row_at(rect).y - before).abs() < 3.0);
}

#[test]
fn dragging_up_the_line_under_a_short_pages_list_shrinks_it_at_once() {
    // Five pages fit in the room the list is given: the drag starts from the rows shown, not
    // from that room, so the line follows the pointer.
    let mut s = Session::new();
    let rect = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    for _ in 0..4 {
        s.execute("page.add", &json!({})).unwrap();
    }
    let first = s.doc().unwrap().pages[0];
    s.execute("page.select", &json!({"id": first})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let before = u.row_at(rect).y;
    let edge = pages_edge_at(&mut u, before);
    let at = |dy: f32| Pos2::new(150.0, edge + dy);
    let button = |p, pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(at(0.0))]);
    u.frame(vec![button(at(0.0), true)]);
    for k in 1..=4 {
        u.frame(vec![Event::PointerMoved(at(-10.0 * k as f32))]);
    }
    u.frame(vec![button(at(-40.0), false)]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let after = u.row_at(rect).y;
    assert!((before - after - 40.0).abs() < 3.0, "the layers moved from {before} to {after}");
}

#[test]
fn the_pages_list_keeps_three_rows_and_leaves_the_layers_room() {
    use crate::layers::{ROW, pages_list_height};
    // The default: 40% of the panel.
    assert_eq!(pages_list_height(None, 800.0), 320.0);
    // Dragged short or tall, it stays within three rows and the room the layers need.
    assert_eq!(pages_list_height(Some(0.0), 800.0), 3.0 * ROW);
    assert_eq!(pages_list_height(Some(5000.0), 800.0), 800.0 - 40.0 - 3.0 * ROW);
    assert_eq!(pages_list_height(Some(f32::NAN), 800.0), 320.0);
    // A panel too short for both keeps the three rows.
    assert_eq!(pages_list_height(Some(500.0), 100.0), 3.0 * ROW);
}

/// Selecting a page that is far down the list automatically scrolls it into view.
#[test]
fn selecting_a_distant_page_scrolls_it_into_view() {
    let mut s = Session::new();
    let rect = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    for _ in 0..40 {
        s.execute("page.add", &json!({})).unwrap();
    }
    let pages = s.doc().unwrap().pages.clone();
    let first = pages[0];
    let last = *pages.last().unwrap();
    s.execute("page.select", &json!({"id": first})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let layer = u.row_at(rect);
    u.frame(vec![]);
    // Select the last page.
    u.app.run("page.select", json!({"id": last}));
    for _ in 0..15 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.pages_seen_page, Some((u.app.session.ds().unwrap().uid, last)));
    let opened = pages_down_to(&mut u, layer.y - 60.0);
    let top = pages.iter().position(|p| Some(p) == opened.first()).unwrap();
    assert!(top > 20, "the list scrolled past its first pages to reveal the selection (top row: page {top})");
}

/// If the active page is filtered out by search, it is not marked as seen
/// until the filter is cleared and its row actually renders.
#[test]
fn filtered_out_active_page_is_seen_only_after_rendering() {
    let mut s = Session::new();
    let p1 = s.doc().unwrap().pages[0];
    let p2 = id(s.execute("page.add", &json!({})).unwrap());
    s.execute("page.rename", &json!({"id": p1, "name": "Alpha"})).unwrap();
    s.execute("page.rename", &json!({"id": p2, "name": "Beta"})).unwrap();
    s.execute("page.select", &json!({"id": p1})).unwrap();
    let uid = s.ds().unwrap().uid;
    let mut u = Ui::new(s);
    assert_eq!(u.app.ui.pages_seen_page, Some((uid, p1)));

    // Filter to only "Alpha", then select "Beta" (p2).
    u.app.ui.page_search = true;
    u.app.ui.page_filter = "Alpha".into();
    u.app.run("page.select", json!({"id": p2}));
    u.frame(vec![]);

    // Beta was filtered out and not rendered, so pages_seen_page has not recorded it.
    assert_ne!(u.app.ui.pages_seen_page, Some((uid, p2)));

    // Clear filter: Beta renders now and is recorded.
    u.app.ui.page_filter.clear();
    u.frame(vec![]);
    assert_eq!(u.app.ui.pages_seen_page, Some((uid, p2)));
}

/// How far the text `hint` is from the middle of the field it's drawn in.
fn off_centre(u: &mut Ui, hint: &str) -> f32 {
    fn walk<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            s => out.push(s),
        }
    }
    u.frame(vec![]);
    let frame = u.frame_output(vec![]);
    let mut shapes = Vec::new();
    frame.shapes.iter().for_each(|c| walk(&c.shape, &mut shapes));
    // Work back through paint order: the canvas behind a floating field can have the same fill.
    let mut shapes = shapes.into_iter().rev();
    let text = shapes.find_map(|s| match s {
        egui::Shape::Text(t) if t.galley.text() == hint => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
        _ => None,
    });
    let text = text.unwrap_or_else(|| panic!("no {hint:?}"));
    let fill = crate::theme::Tokens::get(&u.ctx).field;
    let field = shapes.find_map(|s| match s {
        egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(text) => Some(r.rect),
        _ => None,
    });
    (field.unwrap_or_else(|| panic!("no field around {hint:?}")).center().y - text.y).abs()
}

/// The search fields' text sits in the middle of the field. It hung below it, touching the bottom
/// edge (#1703): the editor was laid out in a box of one line's height.
#[test]
fn search_fields_keep_their_text_in_the_middle() {
    let mut s = Session::new();
    s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let mut u = Ui::new(s);
    (u.app.ui.page_search, u.app.ui.layer_search) = (true, true);
    for hint in ["Search pages", "Find layers"] {
        let off = off_centre(&mut u, hint);
        assert!(off < 1.0, "{hint} is {off} points off the middle");
    }
    u.app.ui.left_tab = crate::LeftTab::Assets;
    let off = off_centre(&mut u, "Search assets");
    assert!(off < 1.0, "Search assets is {off} points off the middle");
    // The variables window's search sat low too (#3728).
    u.app.session.execute("variable.createCollection", &json!({"name": "Spacing"})).unwrap();
    u.app.ui.variables = Some(Default::default());
    u.frame(vec![]);
    // Measure the field at its normal fill colour after the window fades in.
    u.advance_clock(u.ctx.input(|i| i.time) + f64::from(u.ctx.global_style().animation_time));
    let off = off_centre(&mut u, "Search");
    assert!(off < 1.0, "the variables search is {off} points off the middle");
}

#[test]
fn a_shift_range_across_frames_keeps_a_frame_and_not_its_covered_children() {
    let mut s = Session::new();
    let frame1 = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Frame 1"})).unwrap());
    let rect2 = rect(&mut s, "Rect 2", 0.0, Some(frame1));
    let rect3 = rect(&mut s, "Rect 3", 30.0, Some(frame1));
    let frame2 = id(s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 100, "height": 100, "name": "Frame 2"})).unwrap());
    let rect4 = rect(&mut s, "Rect 4", 0.0, Some(frame2));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([frame1, frame2]);
    u.frame(vec![]);
    let (row4, row2) = (u.row_at(rect4), u.row_at(rect2));
    click(&mut u, row4, Modifiers::NONE);
    click(&mut u, row2, SHIFT);
    assert_eq!(
        sorted(u.app.session.selection()),
        sorted(vec![rect4, frame1]),
        "the range keeps Frame 1 and drops its covered children {rect3:?} and {rect2:?}"
    );
}

#[test]
fn a_second_shift_click_after_a_reverse_cross_frame_range_extends_the_range() {
    let mut s = Session::new();
    let frame1 = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Frame 1"})).unwrap());
    let rect2 = rect(&mut s, "Rect 2", 0.0, Some(frame1));
    let rect3 = rect(&mut s, "Rect 3", 30.0, Some(frame1));
    let frame2 = id(s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 100, "height": 100, "name": "Frame 2"})).unwrap());
    let rect4 = rect(&mut s, "Rect 4", 0.0, Some(frame2));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([frame1, frame2]);
    u.frame(vec![]);
    let (row2, row4, row3) = (u.row_at(rect2), u.row_at(rect4), u.row_at(rect3));
    click(&mut u, row2, Modifiers::NONE);
    click(&mut u, row4, SHIFT);
    assert_eq!(sorted(u.app.session.selection()), sorted(vec![rect4, frame1]));
    // Rows run Frame 2, Rect 4, Frame 1, Rect 3, Rect 2: the range from Rect 2 to Rect 3 is those two.
    click(&mut u, row3, SHIFT);
    assert_eq!(sorted(u.app.session.selection()), sorted(vec![rect3, rect2]), "the range still runs from Rect 2, not a toggle");
}

#[test]
fn a_shift_range_inside_one_frame_is_unchanged() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "F"})).unwrap());
    let kids = [0.0, 30.0, 60.0].map(|x| rect(&mut s, "k", x, Some(frame)));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(frame);
    u.frame(vec![]);
    let (first, last) = (u.row_at(kids[0]), u.row_at(kids[2]));
    click(&mut u, first, Modifiers::NONE);
    click(&mut u, last, SHIFT);
    assert_eq!(sorted(u.app.session.selection()), sorted(kids.to_vec()));
}

/// The centre of `id`'s icon, a top-level row: the row's left edge is the first point from the
/// left at which the pointer is over it, and the icon's centre is 8 (margin) + 4 + 22 points
/// further right.
fn icon_of(u: &mut Ui, id: NodeId) -> Pos2 {
    let y = u.row_at(id).y;
    let mut left = None;
    for x in 0..150 {
        let p = Pos2::new(x as f32, y);
        u.app.session.ds_mut().unwrap().hover = None;
        u.frame(vec![Event::PointerMoved(p)]);
        if u.app.session.ds().unwrap().hover == Some(id) {
            left = Some(x as f32);
            break;
        }
    }
    Pos2::new(left.expect("the row has a left edge") + 34.0, y)
}

#[test]
fn the_layer_outline_follows_individual_rectangle_corners_and_undo() {
    let (mut u, [_, _, _, layer]) = four();
    let at = icon_of(&mut u, layer);
    // Compare the painted outline with its own top corners, independent of the icon size.
    let gaps = |u: &mut Ui| {
        let out = u.frame_output(vec![Event::PointerGone]);
        let points = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Path(p) if p.closed && egui::Rect::from_points(&p.points).contains(at) => Some(&p.points),
                _ => None,
            })
            .expect("rectangle mark in the layer row");
        let bounds = egui::Rect::from_points(points);
        [bounds.left_top(), bounds.right_top()].map(|corner| points.iter().map(|p| p.distance(corner)).fold(f32::INFINITY, f32::min))
    };
    let before = gaps(&mut u);
    u.app.session.execute("node.set", &json!({"id": layer, "props": {"topLeftRadius": 10}})).unwrap();
    let [left, right] = gaps(&mut u);
    assert!(left > right, "only the top left corner should recede");
    u.app.session.undo().unwrap();
    assert_eq!(gaps(&mut u), before);
}

/// Measured in Figma's web app, 2026-11-12: a double-click on a layer's icon zooms the canvas to
/// the layer and starts no rename (a double-click on the name renames, as before).
#[test]
fn a_double_click_on_a_layers_icon_zooms_to_it_instead_of_renaming() {
    let mut s = Session::new();
    rect(&mut s, "near", 0.0, None);
    let far = rect(&mut s, "far", 3000.0, None);
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let icon = icon_of(&mut u, far);
    let view = |u: &Ui| {
        let v = &u.app.session.ds().unwrap().view;
        (v.cx, v.cy, v.zoom)
    };
    let before = view(&u);
    for _ in 0..2 {
        u.button(icon, true);
        u.button(icon, false);
    }
    u.frame(vec![]);
    assert_eq!(u.app.ui.rename, None, "a double-click on the icon renames nothing");
    assert_eq!(u.app.session.selection(), vec![far], "the layer is selected");
    let after = view(&u);
    assert_ne!(after, before, "the view moved");
    u.app.session.execute("view.set", &json!({"cx": before.0, "cy": before.1, "zoom": before.2})).unwrap();
    u.app.session.execute("view.zoomSelection", &json!({})).unwrap();
    assert_eq!(after, view(&u), "the view frames the layer, as view.zoomSelection does");
}

/// A double-click's release is also a click on the row; with Ctrl held it must not toggle the layer
/// back out of the selection the zoom just made, nor can Shift restore a range.
#[test]
fn an_icon_double_click_keeps_its_selection_when_a_modifier_is_held() {
    let mut s = Session::new();
    rect(&mut s, "near", 0.0, None);
    let far = rect(&mut s, "far", 3000.0, None);
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let icon = icon_of(&mut u, far);
    let before = (u.app.session.ds().unwrap().view.cx, u.app.session.ds().unwrap().view.zoom);
    for _ in 0..2 {
        for pressed in [true, false] {
            let e = Event::PointerButton { pos: icon, button: egui::PointerButton::Primary, pressed, modifiers: CMD };
            u.frame_with(vec![Event::PointerMoved(icon), e], CMD);
        }
    }
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![far], "the layer stays selected");
    assert_eq!(u.app.ui.rename, None);
    let v = &u.app.session.ds().unwrap().view;
    assert_ne!((v.cx, v.zoom), before, "the view frames the layer");
}

/// A Shift-double-click on an icon leaves just that layer selected, and it becomes the anchor: the
/// next Shift-click selects the range from it, not a toggle.
#[test]
fn an_icon_double_click_becomes_the_range_anchor() {
    let (mut u, [a, b, c, d]) = four();
    u.frame(vec![]);
    let a_row = u.row_at(a);
    click(&mut u, a_row, Modifiers::NONE);
    let icon = icon_of(&mut u, b);
    for _ in 0..2 {
        for pressed in [true, false] {
            let e = Event::PointerButton { pos: icon, button: egui::PointerButton::Primary, pressed, modifiers: SHIFT };
            u.frame_with(vec![Event::PointerMoved(icon), e], SHIFT);
        }
    }
    for _ in 0..30 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.selection(), vec![b], "the icon's layer is all that is selected");
    let d_row = u.row_at(d);
    click(&mut u, d_row, SHIFT);
    assert_eq!(sorted(u.app.session.selection()), sorted(vec![b, c, d]), "the range from the icon's layer");
}

/// Forty rectangles (the first made is the last row) in a window 800 wide, where the toolbar
/// reaches over the Layers panel beside the canvas; what the toolbar covers, and the x of the
/// rows' eyes.
fn long_list_under_the_toolbar() -> (Ui, Vec<NodeId>, egui::Rect, f32) {
    let mut s = Session::new();
    let ids: Vec<_> = (0..40).map(|i| rect(&mut s, &format!("r{i}"), 0.0, None)).collect();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.screen = egui::vec2(800.0, 900.0);
    u.frame(vec![]);
    u.frame(vec![]);
    let bar = crate::toolbar::covered(crate::toolbar::kind(&u.app), &u.app, &u.ctx, u.app.canvas.rect);
    // The eye's column: 24 in from the panel's edge by the canvas.
    let eye = u.app.canvas.rect.min.x - 24.0;
    assert!(bar.x_range().contains(eye), "the toolbar {bar:?} reaches over the eyes at {eye}");
    (u, ids, bar, eye)
}

fn children(u: &Ui) -> Vec<NodeId> {
    u.app.session.doc().unwrap().node(u.app.session.page().unwrap()).unwrap().children.clone()
}

/// Scrolled to its end, the list's last row comes clear of the toolbar reaching over the panel, and
/// its eye and padlock take the clicks.
#[test]
fn the_last_rows_eye_scrolls_clear_of_the_toolbar() {
    let (mut u, ids, bar, eye) = long_list_under_the_toolbar();
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -10000.0),
        modifiers: Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    u.frame(vec![Event::PointerMoved(egui::pos2(150.0, 500.0)), wheel]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let last = u.row_at(ids[0]);
    assert!(last.y + 12.0 < bar.min.y, "the last row at {last:?} clears the toolbar {bar:?}");
    click(&mut u, Pos2::new(eye, last.y), Modifiers::NONE);
    assert!(!u.app.session.doc().unwrap().node(ids[0]).unwrap().visible, "the last row's eye hid its layer");
    // The padlock is beside the eye, 22 nearer the name.
    click(&mut u, Pos2::new(eye - 22.0, last.y), Modifiers::NONE);
    assert!(u.app.session.doc().unwrap().node(ids[0]).unwrap().locked, "the last row's padlock locked its layer");
}

/// A layer dragged and released over the toolbar, where it reaches over the Layers panel, lands
/// nowhere.
#[test]
fn a_layer_released_over_the_toolbar_stays_where_it_was() {
    let (mut u, ids, bar, eye) = long_list_under_the_toolbar();
    let before = children(&u);
    let from = u.row_at(ids[39]);
    let to = Pos2::new(eye, bar.center().y);
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    assert_eq!(children(&u), before, "the release over the toolbar moved no layer");
}
