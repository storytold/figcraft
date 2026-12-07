//! A right-to-left UI language mirrors the toolbar and the tab strip, driven through egui
//! headless: the tools run from the pill's right end and their flyouts open leftwards from their
//! button; Home and the first tab are at the strip's right, a tab's close button is at its left,
//! and dragging a tab follows the mirrored order. An English window is as it was.

use egui::accesskit::Role;
use egui::{Rect, pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// Every AccessKit node of the next frame with `role`: its label and bounds.
fn nodes(u: &mut Ui, role: Role) -> Vec<(String, Rect)> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let update = out.platform_output.accesskit_update.expect("an AccessKit update");
    update
        .nodes
        .into_iter()
        .filter(|(_, n)| n.role() == role)
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            Some((n.label()?.to_string(), Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))))
        })
        .collect()
}

/// The bounds of the node with `role` labelled `label`.
fn bounds(u: &mut Ui, role: Role, label: &str) -> Rect {
    nodes(u, role).into_iter().find(|(l, _)| l == label).map(|(_, r)| r).unwrap_or_else(|| panic!("no {label:?} on screen"))
}

fn ui_from(s: Session, mirrored: bool) -> Ui {
    let mut u = Ui::new(s);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u.frame(vec![]);
    u
}

/// A window with files A, B and C open, in that order, C shown.
fn three_files(mirrored: bool) -> Ui {
    let mut s = Session::new();
    for (k, name) in ["A", "B", "C"].into_iter().enumerate() {
        if k > 0 {
            s.execute("file.new", &json!({})).unwrap();
        }
        s.execute("file.rename", &json!({"name": name})).unwrap();
    }
    ui_from(s, mirrored)
}

fn names(u: &Ui) -> Vec<String> {
    u.app.session.docs.iter().map(|d| d.doc.name.clone()).collect()
}

/// The middle x of each of `labels`' tabs, in that order.
fn tab_xs(u: &mut Ui, labels: &[&str]) -> Vec<f32> {
    let tabs = nodes(u, Role::Tab);
    labels.iter().map(|l| tabs.iter().find(|(t, _)| t == l).unwrap_or_else(|| panic!("no tab {l:?}")).1.center().x).collect()
}

#[test]
fn the_tab_strip_runs_from_the_right_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let xs = tab_xs(&mut u, &["Home", "A", "B", "C"]);
        let reads_on = |a: f32, b: f32| if mirrored { a > b } else { a < b };
        assert!(xs.windows(2).all(|w| reads_on(w[0], w[1])), "mirrored: {mirrored}, Home, A, B, C at {xs:?}");
        let width = u.screen.x;
        if mirrored {
            assert!(xs[0] > width / 2.0 && xs[3] > width / 2.0, "the tabs start at the right: {xs:?}");
        } else {
            assert!(xs[3] < width / 2.0, "the tabs start at the left: {xs:?}");
        }
    }
}

/// Whether file `uid`'s tab closed, or is asking about its unsaved changes before it closes.
fn closing(u: &Ui, uid: u64) -> bool {
    !u.app.session.docs.iter().any(|d| d.uid == uid) || u.app.ui.close_tab == Some(crate::windows::TabClose::Ask(uid))
}

#[test]
fn a_tabs_close_button_is_on_its_left_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let uid = u.app.session.docs[1].uid;
        let body = bounds(&mut u, Role::Tab, "B");
        // The close button is past the tab's body: at its end, its left when mirrored.
        let close = pos2(if mirrored { body.min.x - 14.0 } else { body.max.x + 14.0 }, body.center().y);
        u.button(close, true);
        u.button(close, false);
        u.frame(vec![]);
        assert!(closing(&u, uid), "mirrored: {mirrored}, the click at {close:?} didn't close B");
        // The other side of B's body is its neighbour A, not B's close button.
        let mut u = three_files(mirrored);
        let uid = u.app.session.docs[1].uid;
        let body = bounds(&mut u, Role::Tab, "B");
        let other = pos2(if mirrored { body.max.x + 14.0 } else { body.min.x - 14.0 }, body.center().y);
        u.button(other, true);
        u.button(other, false);
        u.frame(vec![]);
        assert!(!closing(&u, uid), "mirrored: {mirrored}, the click at {other:?} closed B");
    }
}

#[test]
fn dragging_a_tab_follows_the_mirrored_order() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let xs = tab_xs(&mut u, &["A", "C"]);
        let y = bounds(&mut u, Role::Tab, "A").center().y;
        // A dropped past C, further along the strip: last.
        let past = if mirrored { xs[1] - 40.0 } else { xs[1] + 40.0 };
        u.drag_to(pos2(xs[0], y), pos2(past, y));
        u.button(pos2(past, y), false);
        u.frame(vec![]);
        assert_eq!(names(&u), ["B", "C", "A"], "mirrored: {mirrored}");
        // And back before B, the strip's first file tab.
        let xs = tab_xs(&mut u, &["A", "B"]);
        let before = if mirrored { xs[1] + 40.0 } else { xs[1] - 40.0 };
        u.drag_to(pos2(xs[0], y), pos2(before, y));
        u.button(pos2(before, y), false);
        u.frame(vec![]);
        assert_eq!(names(&u), ["A", "B", "C"], "mirrored: {mirrored}");
    }
}

/// The middle x of each of the toolbar buttons `labels` (the buttons level with the Move tool).
fn tool_xs(u: &mut Ui, labels: &[&str]) -> Vec<f32> {
    let buttons = nodes(u, Role::Button);
    let row = buttons.iter().find(|(t, _)| t == "Move").expect("the Move tool").1.center().y;
    let in_pill: Vec<_> = buttons.iter().filter(|(_, r)| (r.center().y - row).abs() < 12.0).collect();
    labels.iter().map(|l| in_pill.iter().find(|(t, _)| t == l).unwrap_or_else(|| panic!("no {l:?} button")).1.center().x).collect()
}

fn design_file(mirrored: bool) -> Ui {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    ui_from(s, mirrored)
}

#[test]
fn the_toolbar_runs_from_the_right_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = design_file(mirrored);
        let xs = tool_xs(&mut u, &["Move", "Move tools", "Frame", "Rectangle", "Pen", "Text", "Comment", "Actions", "Draw", "Design", "Inspect"]);
        let reads_on = |a: f32, b: f32| if mirrored { a > b } else { a < b };
        assert!(xs.windows(2).all(|w| reads_on(w[0], w[1])), "mirrored: {mirrored}, the toolbar at {xs:?}");
        // The pill stays centred under the canvas: only the order of its items flips.
        let canvas = u.app.canvas.rect;
        let middle = (xs[0] + xs[xs.len() - 1]) / 2.0;
        assert!((middle - canvas.center().x).abs() < 20.0, "mirrored: {mirrored}, {middle} vs {}", canvas.center().x);
    }
}

#[test]
fn a_tool_flyout_opens_on_the_mirrored_side() {
    for mirrored in [false, true] {
        let mut u = design_file(mirrored);
        let button = bounds(&mut u, Role::Button, "Rectangle");
        u.app.ui.tool_flyout = Some("shape");
        u.frame(vec![]);
        let items = nodes(&mut u, Role::MenuItemCheckBox);
        let item = items.iter().find(|(l, _)| l == "Ellipse").map(|(_, r)| *r).expect("the Shape tools flyout");
        assert!(item.max.y < button.min.y, "the flyout is above the pill");
        if mirrored {
            assert!((item.max.x - (button.max.x - 8.0)).abs() < 0.5, "its right edge on the button's, opening leftwards: {item:?} {button:?}");
        } else {
            assert!((item.min.x - (button.min.x + 8.0)).abs() < 0.5, "its left edge on the button's, opening rightwards: {item:?} {button:?}");
        }
    }
}
