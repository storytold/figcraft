//! Real field and canvas gestures for #402; distances are checked in the engine document.
use crate::layers_drag_tests::Ui;
use egui::{Event, Id, Key, Modifiers, Pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

fn scene(grid: bool) -> (Ui, Vec<NodeId>) {
    let mut s = Session::new();
    let mut ids = vec![];
    for row in 0..if grid { 2 } else { 1 } {
        for col in 0..3 {
            let id = NodeId(
                s.execute("shape.rectangle", &json!({"x":100+col*80,"y":100+row*100,"width":50,"height":60})).unwrap()["id"].as_u64().unwrap(),
            );
            ids.push(id);
        }
    }
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let u = Ui::new(s);
    (u, ids)
}
fn xy(u: &Ui, id: NodeId) -> (f64, f64) {
    let b = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0)
}
fn key(u: &mut Ui, k: Key) {
    u.frame(vec![
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![]);
}
fn drag(u: &mut Ui, p: Pos2, by: egui::Vec2, release: bool) {
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    for i in 1..=4 {
        u.frame(vec![Event::PointerMoved(p + by * i as f32 / 4.)]);
    }
    if release {
        u.button(p + by, false);
        u.frame(vec![]);
    }
}

/// Asserts typed and scrubbed spacing changes take effect with exactly one undo step.
#[test]
fn spacing_fields_type_scrub_and_keep_one_undo_step() {
    let (mut u, ids) = scene(true);
    let field = Id::unique(("selection_spacing", "horizontal"));
    let p = u.ctx.read_response(field.with("field")).unwrap().rect.center();
    let history = u.app.session.undo_depth().0;
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    u.frame(vec![Event::Text("45.5".into())]);
    key(&mut u, Key::Enter);
    assert_eq!(xy(&u, ids[1]), (195.5, 100.));
    assert_eq!(xy(&u, ids[4]), (195.5, 200.));
    assert_eq!(u.app.session.undo_depth().0, history + 1);
    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    let lead = u.ctx.read_response(field.with("lead")).unwrap().rect.center();
    drag(&mut u, lead, vec2(16., 0.), true);
    assert_eq!(xy(&u, ids[1]), (188., 100.));
    assert_eq!(u.app.session.undo_depth().0, history + 1);
    u.app.run("edit.undo", json!({}));
    assert_eq!(xy(&u, ids[1]), (180., 100.));
}

#[test]
fn canvas_gap_drag_keeps_selection_and_undo_redo_for_both_grid_axes() {
    for (vertical, point) in [(false, (165., 130.)), (true, (125., 180.))] {
        let (mut u, ids) = scene(true);
        let before = u.app.session.undo_depth().0;
        let p = u.app.to_screen(point.0, point.1);
        let output = u.frame_output(vec![Event::PointerMoved(p)]);
        assert_eq!(output.platform_output.cursor_icon, if vertical { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal });
        let z = u.app.session.ds().unwrap().view.zoom as f32;
        drag(&mut u, p, if vertical { vec2(0., 20. * z) } else { vec2(20. * z, 0.) }, true);
        assert_eq!(u.app.session.selection(), ids);
        assert_eq!(xy(&u, ids[1]), if vertical { (180., 100.) } else { (200., 100.) });
        assert_eq!(xy(&u, ids[3]), if vertical { (100., 220.) } else { (100., 200.) });
        assert_eq!(u.app.session.undo_depth().0, before + 1);
        u.app.run("edit.undo", json!({}));
        assert_eq!(xy(&u, ids[4]), (180., 200.));
        u.app.run("edit.redo", json!({}));
        assert_eq!(xy(&u, ids[4]), if vertical { (180., 220.) } else { (200., 200.) });
    }
}

/// Asserts Escape rolls a spacing drag back, and releasing outside the window commits once
/// while keeping the selection.
#[test]
fn escape_rolls_back_and_an_outside_release_finishes_the_gesture() {
    let (mut u, ids) = scene(false);
    let before = u.app.session.undo_depth().0;
    // A canvas handle takes the keyboard from a previously focused panel field.
    let field = u.ctx.read_response(Id::unique(("selection_spacing", "horizontal")).with("field")).unwrap().rect.center();
    u.button(field, true);
    u.button(field, false);
    u.frame(vec![]);
    let p = u.app.to_screen(165., 130.);
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(20. * z, 0.), false);
    assert_eq!(xy(&u, ids[1]), (200., 100.));
    key(&mut u, Key::Escape);
    u.button(p + vec2(20. * z, 0.), false);
    u.frame(vec![]);
    assert_eq!(xy(&u, ids[1]), (180., 100.));
    assert_eq!(u.app.session.undo_depth().0, before);
    assert_eq!(u.app.session.selection(), ids);
    drag(&mut u, p, vec2(20. * z, 0.), false);
    // Leave the window while held; releasing with no pointer position still commits once.
    u.frame(vec![Event::PointerGone]);
    u.frame(vec![Event::PointerButton {
        pos: Pos2::new(-1., -1.),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    u.frame(vec![]);
    assert_eq!(u.app.session.undo_depth().0, before + 1);
    assert!(u.app.session.ds().unwrap().interaction.is_none());
}

#[test]
fn switching_documents_cancels_only_the_spacing_documents_gesture() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(165., 130.);
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(20. * z, 0.), false);
    u.app.run("file.new", json!({}));
    u.app.session.begin_interaction("Unrelated").unwrap();
    u.frame(vec![]);
    assert!(u.app.session.ds().unwrap().interaction.is_some());
    u.app.session.active = 0;
    assert_eq!(xy(&u, ids[1]), (180., 100.));
    assert!(u.app.session.ds().unwrap().interaction.is_none());
}

#[test]
fn handle_click_is_a_noop_and_modifiers_can_be_held_before_pressing() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(165., 130.);
    let before = u.app.session.undo_depth().0;
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.undo_depth().0, before);
    for (modifiers, delta, gap) in [(Modifiers::SHIFT, 17., 50.), (Modifiers::ALT, 17.25, 47.3)] {
        let (mut u, ids) = scene(false);
        let p = u.app.to_screen(165., 130.);
        let z = u.app.session.ds().unwrap().view.zoom as f32;
        u.frame_with(vec![Event::PointerMoved(p)], modifiers);
        u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers }], modifiers);
        for k in 1..=4 {
            u.frame_with(vec![Event::PointerMoved(p + vec2(delta * z * k as f32 / 4., 0.))], modifiers);
        }
        u.frame_with(
            vec![Event::PointerButton { pos: p + vec2(delta * z, 0.), button: egui::PointerButton::Primary, pressed: false, modifiers }],
            modifiers,
        );
        u.frame(vec![]);
        assert!((xy(&u, ids[1]).0 - 150. - gap).abs() < 1e-6);
    }
    assert_eq!(xy(&u, ids[1]), (180., 100.));
}

#[test]
fn undo_while_dragging_cancels_the_gesture_without_undoing_an_earlier_edit() {
    let (mut u, ids) = scene(false);
    let before = u.app.session.undo_depth().0;
    let p = u.app.to_screen(165., 130.);
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(20. * z, 0.), false);
    let m = Modifiers::COMMAND;
    u.frame_with(
        vec![
            Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: m },
            Event::Key { key: Key::Z, physical_key: None, pressed: false, repeat: false, modifiers: m },
        ],
        m,
    );
    u.button(p + vec2(20. * z, 0.), false);
    u.frame(vec![]);
    assert_eq!(u.app.session.undo_depth().0, before);
    assert_eq!(xy(&u, ids[1]), (180., 100.));
    assert_eq!(u.app.session.selection(), ids);
}

#[test]
fn stationary_gap_drag_does_not_change_the_document_again() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(165., 130.);
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(20. * z, 0.), false);
    assert_eq!(xy(&u, ids[1]), (200., 100.));
    let revision = u.app.session.ds().unwrap().revision;
    let doc = u.app.session.ds().unwrap().doc.clone();
    for _ in 0..5 {
        u.frame(vec![]);
        u.frame(vec![Event::PointerMoved(p + vec2(20.2 * z, 0.))]);
    }
    assert_eq!(u.app.session.ds().unwrap().revision, revision);
    assert!(std::sync::Arc::ptr_eq(&doc, &u.app.session.ds().unwrap().doc));
    u.button(p + vec2(20.2 * z, 0.), false);
    assert_eq!(xy(&u, ids[1]), (200., 100.));
}

#[test]
fn reorder_ring_drag_inserts_across_grid_rows_as_one_undo_step() {
    let (mut u, ids) = scene(true);
    let before = u.app.session.undo_depth().0;
    let p = u.app.to_screen(125., 130.);
    let target = u.app.to_screen(205., 230.);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::Grab);
    drag(&mut u, p, target - p, true);
    assert_eq!(xy(&u, ids[0]), (180., 200.));
    assert_eq!(xy(&u, ids[3]), (260., 100.));
    assert_eq!(u.app.session.selection(), ids);
    assert_eq!(u.app.session.undo_depth().0, before + 1);
    u.app.run("edit.undo", json!({}));
    assert_eq!(xy(&u, ids[0]), (100., 100.));
    u.app.run("edit.redo", json!({}));
    assert_eq!(xy(&u, ids[0]), (180., 200.));
}

#[test]
fn an_irregular_grid_ring_drag_targets_the_slot_under_the_pointer() {
    // An incomplete grid, gaps 20: a large layer, a small one right of it and one below it.
    let mut s = Session::new();
    let ids: Vec<NodeId> = [(100, 100, 200), (320, 100, 50), (100, 320, 50)]
        .into_iter()
        .map(|(x, y, size)| NodeId(s.execute("shape.rectangle", &json!({"x":x,"y":y,"width":size,"height":size})).unwrap()["id"].as_u64().unwrap()))
        .collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let mut u = Ui::new(s);
    let before = u.app.session.doc().unwrap().clone();
    let history = u.app.session.undo_depth().0;
    let p = centre(&u, ids[2]);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::Grab, "the small layer shows a ring");
    // Inside the large layer, yet nearer the dragged layer's own centre than the large one's.
    let target = u.app.to_screen(130., 280.);
    assert!(target.distance(p) < target.distance(centre(&u, ids[0])));
    drag(&mut u, p, target - p, false);
    let (big, right, below) = (xy(&u, ids[0]), xy(&u, ids[1]), xy(&u, ids[2]));
    assert_eq!(below, (100., 100.), "previewed in the first slot while dragging");
    assert!(big.0 > below.0 && big.1 == below.1 && right.0 == below.0 && right.1 > below.1);
    u.button(target, false);
    u.frame(vec![]);
    assert_eq!(xy(&u, ids[2]), (100., 100.));
    assert_eq!(u.app.session.selection(), ids);
    assert_eq!(u.app.session.undo_depth().0, history + 1);
    u.app.run("edit.undo", json!({}));
    assert_eq!(u.app.session.doc().unwrap(), &before);
}

#[test]
fn a_click_on_one_of_several_selected_layers_selects_it() {
    let (mut u, ids) = scene(false);
    // The reorder ring sits at the layer's centre and takes the press; a click (no drag) on it is
    // a click on the layer, which then has the selection to itself.
    let p = u.app.to_screen(125., 130.);
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![ids[0]], "the click selects the layer whose ring it hit");
}

#[test]
fn the_press_modifiers_decide_whether_a_ring_release_is_a_click() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(125., 130.);
    let shift = Modifiers::SHIFT;
    // Shift is down at the press and let go before the release: the ring keeps its Shift meaning.
    u.frame_with(vec![Event::PointerMoved(p)], shift);
    u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: shift }], shift);
    u.frame(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), ids, "letting Shift go before the release doesn't make it a plain click");
}

#[test]
fn releasing_a_ring_outside_the_canvas_ends_a_drag_even_without_motion() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(125., 130.);
    u.frame(vec![Event::PointerMoved(p)]);
    u.button(p, true);
    // The pointer leaves before any in-canvas motion is seen, so `moved` stays false.
    u.frame(vec![Event::PointerGone]);
    u.button(Pos2::new(-1., -1.), false);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), ids, "a release away from the press ends a drag, not a click");
}

#[test]
fn reorder_ring_escape_click_and_returning_home_make_no_undo_step() {
    for action in [0, 1, 2] {
        let (mut u, ids) = scene(false);
        let history = u.app.session.undo_depth().0;
        let before = u.app.session.doc().unwrap().clone();
        let p = u.app.to_screen(125., 130.);
        let target = u.app.to_screen(285., 130.);
        u.frame(vec![Event::PointerMoved(p)]);
        if action == 0 {
            u.button(p, true);
        } else {
            drag(&mut u, p, target - p, false);
            assert_eq!(xy(&u, ids[0]), (260., 100.));
            if action == 1 {
                key(&mut u, Key::Escape);
            } else {
                u.frame(vec![Event::PointerMoved(p)]);
            }
        }
        u.button(p, false);
        u.frame(vec![]);
        assert_eq!(u.app.session.doc().unwrap(), &before);
        assert_eq!(u.app.session.undo_depth().0, history);
        if action == 0 {
            // The press on a ring that doesn't drag is a click on that layer.
            assert_eq!(u.app.session.selection(), vec![ids[0]], "a click on a ring selects its layer");
        } else {
            assert_eq!(u.app.session.selection(), ids);
        }
        assert!(u.app.session.ds().unwrap().interaction.is_none());
    }
}

#[test]
fn command_drag_swaps_and_a_stationary_pointer_keeps_the_preview() {
    let (mut u, ids) = scene(true);
    let p = u.app.to_screen(125., 130.);
    let target = u.app.to_screen(205., 230.);
    // The modifier can already be down when the handle is pressed.
    let m = Modifiers::COMMAND;
    u.frame_with(vec![Event::PointerMoved(p)], m);
    u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: m }], m);
    u.frame_with(vec![Event::PointerMoved(target)], m);
    assert_eq!(xy(&u, ids[0]), (180., 200.));
    assert_eq!(xy(&u, ids[4]), (100., 100.));
    assert_eq!(xy(&u, ids[1]), (180., 100.));
    let snapshot = u.app.session.ds().unwrap().doc.clone();
    for _ in 0..5 {
        u.frame_with(vec![], m);
    }
    assert!(std::sync::Arc::ptr_eq(&snapshot, &u.app.session.ds().unwrap().doc));
    // Changing modifiers without moving the pointer switches to insertion.
    u.frame(vec![]);
    assert_eq!(xy(&u, ids[1]), (100., 100.));
    assert_eq!(xy(&u, ids[4]), (100., 200.));
    u.button(target, false);
}

#[test]
fn switching_documents_during_reordering_rolls_back_its_owner() {
    let (mut u, ids) = scene(false);
    let before = u.app.session.doc().unwrap().clone();
    let p = u.app.to_screen(125., 130.);
    let target = u.app.to_screen(285., 130.);
    drag(&mut u, p, target - p, false);
    u.app.run("file.new", json!({}));
    u.app.session.begin_interaction("Unrelated").unwrap();
    u.frame(vec![]);
    assert!(u.app.session.ds().unwrap().interaction.is_some());
    u.app.session.active = 0;
    assert_eq!(u.app.session.doc().unwrap(), &before);
    assert_eq!(u.app.session.selection(), ids);
}

#[test]
fn reorder_release_outside_window_commits_and_undo_while_dragging_cancels() {
    for undo in [false, true] {
        let (mut u, ids) = scene(false);
        let history = u.app.session.undo_depth().0;
        let p = u.app.to_screen(125., 130.);
        let target = u.app.to_screen(285., 130.);
        drag(&mut u, p, target - p, false);
        if undo {
            let m = Modifiers::COMMAND;
            u.frame_with(vec![Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: m }], m);
        }
        u.frame(vec![Event::PointerGone]);
        u.button(Pos2::new(-1., -1.), false);
        u.frame(vec![]);
        assert_eq!(u.app.session.undo_depth().0, history + usize::from(!undo));
        assert_eq!(xy(&u, ids[0]), if undo { (100., 100.) } else { (260., 100.) });
        assert!(u.app.session.ds().unwrap().interaction.is_none());
    }
}

#[test]
fn an_externally_finished_reorder_cannot_resume_on_later_pointer_motion() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(125., 130.);
    let target = u.app.to_screen(285., 130.);
    drag(&mut u, p, target - p, false);
    u.app.session.commit_interaction().unwrap();
    let history = u.app.session.undo_depth().0;
    let committed = u.app.session.doc().unwrap().clone();
    let middle = u.app.to_screen(205., 130.);
    u.frame(vec![Event::PointerMoved(middle)]);
    u.button(middle, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &committed);
    assert_eq!(u.app.session.undo_depth().0, history);
    assert_eq!(xy(&u, ids[0]), (260., 100.));
}

#[test]
fn small_layers_on_screen_have_no_reorder_ring_and_drag_the_selection_from_their_middle() {
    let mut u = Ui::new(Session::new());
    let z = u.app.session.ds().unwrap().view.zoom;
    // 12 px squares 36 px apart on screen: a regular row, too small for rings.
    let ids: Vec<NodeId> = (0..3)
        .map(|col| {
            let p = json!({"x": (100. + f64::from(col) * 36.) / z, "y": 100. / z, "width": 12. / z, "height": 12. / z});
            NodeId(u.app.session.execute("shape.rectangle", &p).unwrap()["id"].as_u64().unwrap())
        })
        .collect();
    u.app.session.execute("select.set", &json!({"ids": ids})).unwrap();
    let before: Vec<_> = ids.iter().map(|id| xy(&u, *id)).collect();
    let p = u.app.to_screen(before[0].0 + 6. / z, before[0].1 + 6. / z);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_ne!(output.platform_output.cursor_icon, egui::CursorIcon::Grab);
    drag(&mut u, p, vec2(0., 60.), true);
    let after: Vec<_> = ids.iter().map(|id| xy(&u, *id)).collect();
    assert!(after[0].1 > before[0].1, "the selection moved: {before:?} -> {after:?}");
    assert!(
        before.iter().zip(&after).all(|(b, a)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1 - (after[0].1 - before[0].1)).abs() < 1e-6),
        "all together, in order"
    );
    assert_eq!(u.app.session.selection(), ids);
}

/// The spacing handles shrink with the layers beside them on screen as the zoom goes out, and
/// leave the gaps once they would cover the layers: a drag there then moves the selection.
#[test]
fn spacing_handles_shrink_with_the_zoom_and_hide_between_small_layers() {
    // The grid's layers are 50 x 60: a gap between columns runs along 60 units, one between rows
    // along 50. Bars are 20 px at full size, down to 10 px, and hidden below 24 px of layer.
    for (zoom, columns, rows) in
        [(2.0, Some(20.0), Some(20.0)), (1.0, Some(20.0), Some(20.0)), (0.6, Some(15.0), Some(12.5)), (0.45, Some(11.25), None), (0.3, None, None)]
    {
        let (mut u, ids) = scene(true);
        u.app.session.ds_mut().unwrap().view.zoom = zoom;
        // Hover the selection away from any gap, so the handles show without being hot.
        let corner = u.app.to_screen(101., 101.);
        let output = u.frame_output(vec![Event::PointerMoved(corner)]);
        let bars: Vec<(bool, f32)> = crate::live_tests::flat(&output.shapes)
            .iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points: [a, b], stroke } if stroke.color == crate::handles::PINK => Some((a.x == b.x, a.distance(*b))),
                _ => None,
            })
            .collect();
        // Upright bars sit between columns (two rows of them), flat ones between rows.
        let upright: Vec<f32> = bars.iter().filter(|b| b.0).map(|b| b.1).collect();
        let flat: Vec<f32> = bars.iter().filter(|b| !b.0).map(|b| b.1).collect();
        assert_eq!(upright.len(), if columns.is_some() { 4 } else { 0 }, "zoom {zoom}");
        assert_eq!(flat.len(), if rows.is_some() { 3 } else { 0 }, "zoom {zoom}");
        for (lengths, expected) in [(upright, columns), (flat, rows)] {
            for length in lengths {
                assert!(expected.is_some_and(|e| (length - e).abs() < 1e-3), "zoom {zoom}: {length} for {expected:?}");
            }
        }
        if columns.is_none() {
            // Pressing in a gap drags the whole selection; the spacing stays.
            let p = u.app.to_screen(165., 130.);
            let output = u.frame_output(vec![Event::PointerMoved(p)]);
            assert_ne!(output.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
            drag(&mut u, p, vec2(20., 0.), true);
            let (a, b) = (xy(&u, ids[0]), xy(&u, ids[1]));
            assert!(a.0 > 100., "the selection moved");
            assert!((b.0 - a.0 - 80.).abs() < 1e-6, "the gap is unchanged");
        }
    }
}

/// The pink handle bars drawn this frame, by their centres on screen.
fn bars(output: &egui::FullOutput) -> Vec<Pos2> {
    crate::live_tests::flat(&output.shapes)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points: [a, b], stroke } if stroke.color == crate::handles::PINK => Some(a.lerp(*b, 0.5)),
            _ => None,
        })
        .collect()
}

/// The row's layers 100..150, 180..230 and 260..310 (from [`scene`]) and a wide layer under them
/// from `x`, `w` wide, all selected.
fn wide_scene(x: i32, w: i32) -> (Ui, Vec<NodeId>) {
    let (mut u, mut ids) = scene(false);
    let wide = u.app.session.execute("shape.rectangle", &json!({"x":x,"y":200,"width":w,"height":60})).unwrap()["id"].as_u64().unwrap();
    ids.push(NodeId(wide));
    u.app.session.execute("select.set", &json!({"ids":ids})).unwrap();
    u.frame(vec![]);
    (u, ids)
}

/// A wide layer under a row, lined up with the row's first or last layer or with none of them,
/// leaves the row's handles in its own gaps, one in each, and puts none on a layer.
#[test]
fn a_wide_layer_under_a_row_leaves_the_rows_handles_in_its_gaps() {
    for (x, w) in [(100, 210), (40, 270), (40, 271)] {
        let (mut u, ids) = wide_scene(x, w);
        // Hover a layer, not a gap, so the handles show without being hot.
        let output = u.frame_output(vec![Event::PointerMoved(u.app.to_screen(101., 101.))]);
        let bars = bars(&output);
        let doc = u.app.session.doc().unwrap();
        for id in &ids {
            let b = doc.world_bounds(*id).unwrap();
            let r = egui::Rect::from_two_pos(u.app.to_screen(b.x0, b.y0), u.app.to_screen(b.x1, b.y1));
            assert!(bars.iter().all(|p| !r.contains(*p)), "wide layer at {x}: a handle on a layer: {bars:?}");
        }
        let (top, bottom) = (u.app.to_screen(0., 100.).y, u.app.to_screen(0., 160.).y);
        let in_row: Vec<f32> = bars.iter().filter(|p| p.y > top && p.y < bottom).map(|p| p.x).collect();
        for (x0, x1) in [(150., 180.), (230., 260.)] {
            let (lo, hi) = (u.app.to_screen(x0, 0.).x, u.app.to_screen(x1, 0.).x);
            assert_eq!(in_row.iter().filter(|x| **x > lo && **x < hi).count(), 1, "wide layer at {x}: one handle in {x0}..{x1}: {in_row:?}");
        }
        assert_eq!(in_row.len(), 2, "wide layer at {x}: {in_row:?}");
    }
}

/// A wide layer above a row of smaller ones has a handle over each of them, not one at a side.
#[test]
fn a_wide_layer_above_a_row_has_a_handle_over_each_layer() {
    let mut s = Session::new();
    let mut ids = vec![NodeId(s.execute("shape.rectangle", &json!({"x":100,"y":100,"width":210,"height":60})).unwrap()["id"].as_u64().unwrap())];
    for x in [100, 180, 260] {
        ids.push(NodeId(s.execute("shape.rectangle", &json!({"x":x,"y":200,"width":50,"height":60})).unwrap()["id"].as_u64().unwrap()));
    }
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let mut u = Ui::new(s);
    let output = u.frame_output(vec![Event::PointerMoved(u.app.to_screen(101., 101.))]);
    let (top, bottom) = (u.app.to_screen(0., 160.).y, u.app.to_screen(0., 200.).y);
    let flat: Vec<f32> = bars(&output).iter().filter(|p| p.y > top && p.y < bottom).map(|p| p.x).collect();
    for x0 in [100., 180., 260.] {
        let (lo, hi) = (u.app.to_screen(x0, 0.).x, u.app.to_screen(x0 + 50., 0.).x);
        assert_eq!(flat.iter().filter(|x| **x > lo && **x < hi).count(), 1, "one handle over the layer at {x0}: {flat:?}");
    }
}

/// The texts drawn this frame within 40 points of `near` (a handle's label beside it).
fn labels(output: &egui::FullOutput, near: Pos2) -> Vec<String> {
    crate::live_tests::flat(&output.shapes)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if egui::Rect::from_min_size(t.pos, t.galley.size()).center().distance(near) < 40. => {
                Some(t.galley.text().trim().to_owned())
            }
            _ => None,
        })
        .collect()
}

/// While a drag moves the layers onto and past one another, the pressed handle stays with its two
/// layers and its label shows the spacing being applied.
#[test]
fn the_dragged_handle_stays_and_shows_its_gap_as_layers_cross() {
    let (mut u, ids) = scene(false);
    let p = u.app.to_screen(165., 130.);
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    // From 30 to -50 (the layers start together), then to -55 (they have passed each other).
    drag(&mut u, p, vec2(-80. * z, 0.), false);
    for (by, gap) in [(-80., "-50"), (-85., "-55")] {
        let at = p + vec2(by * z, 0.);
        u.frame(vec![Event::PointerMoved(at)]);
        // The handle and its label follow the layers as shown: let the drag's pixels arrive.
        crate::canvas_drag_tests::settle(&mut u);
        let output = u.frame_output(vec![Event::PointerMoved(at)]);
        let b = u.app.session.doc().unwrap().world_bounds(ids[1]).unwrap();
        assert!((b.x0 - u.app.session.doc().unwrap().world_bounds(ids[0]).unwrap().x1 - gap.parse::<f64>().unwrap()).abs() < 1e-6);
        let bars = bars(&output);
        assert_eq!(bars.len(), 1, "the pressed handle alone, at {gap}");
        // Not the gap of the layers' new order (-45 once they have passed each other).
        assert_eq!(labels(&output, bars[0]), [gap], "its label, at {gap}");
    }
    u.button(p + vec2(-85. * z, 0.), false);
}

/// With mixed gaps, a handle is labelled with its own gap and a drag on it widens that gap alone:
/// the next gap in the row keeps its size and nothing overlaps.
#[test]
fn a_drag_on_a_mixed_gap_changes_only_that_gap() {
    // The wide layer (100..210) shares the first column: the columns are -30 and 30 apart.
    let (mut u, ids) = wide_scene(100, 110);
    let p = u.app.to_screen(165., 130.);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal);
    let labels: Vec<String> = crate::live_tests::flat(&output.shapes)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().trim().to_owned()),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|l| l == "30"), "labelled with the gap it sits in: {labels:?}");
    let before = u.app.session.undo_depth().0;
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(10. * z, 0.), true);
    let x = |i: usize| u.app.session.doc().unwrap().world_bounds(ids[i]).unwrap();
    assert!((x(1).x0 - x(0).x1 - 40.).abs() < 1e-6, "the dragged gap grew: {:?}", x(1));
    assert!((x(2).x0 - x(1).x1 - 30.).abs() < 1e-6, "the next gap kept its size: {:?}", x(2));
    assert_eq!(xy(&u, ids[3]), (100., 200.), "the wide layer stays");
    assert_eq!(u.app.session.undo_depth().0, before + 1);
}

/// In a grid whose column is wider than one of its cells, the handle beside that cell sits in
/// its gap and is labelled with it; a drag widens that gap by as much as the pointer moved and
/// leaves the other row's gap as it was.
#[test]
fn a_handle_beside_a_narrow_cell_shows_and_drags_its_own_gap() {
    let mut s = Session::new();
    let mut ids = vec![];
    // Columns 100..150 and 180..230, 30 apart; the lower left cell is 20 wide, 60 from its neighbour.
    for (x, y, w) in [(100, 100, 50), (180, 100, 50), (100, 200, 20), (180, 200, 50)] {
        ids.push(NodeId(s.execute("shape.rectangle", &json!({"x":x,"y":y,"width":w,"height":60})).unwrap()["id"].as_u64().unwrap()));
    }
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let mut u = Ui::new(s);
    let p = u.app.to_screen(150., 230.);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal, "the handle sits in the cells' gap");
    let labels: Vec<String> = crate::live_tests::flat(&output.shapes)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().trim().to_owned()),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|l| l == "60"), "labelled with the gap it sits in: {labels:?}");
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(10. * z, 0.), true);
    let gap = |u: &Ui, a: usize, b: usize| {
        let doc = u.app.session.doc().unwrap();
        doc.world_bounds(ids[b]).unwrap().x0 - doc.world_bounds(ids[a]).unwrap().x1
    };
    assert!((gap(&u, 2, 3) - 70.).abs() < 1e-6, "the gap grew by the drag: {}", gap(&u, 2, 3));
    assert!((gap(&u, 0, 1) - 30.).abs() < 1e-6, "the upper row's gap is kept: {}", gap(&u, 0, 1));
}

/// Two small layers lined up with each edge of a wide one share its column; a gap between them
/// that happens to equal the gap to the next column is still not a column gap, so a drag on it
/// changes that gap and not the next column's.
#[test]
fn a_gap_inside_one_column_drags_alone_even_when_it_matches_the_column_gap() {
    let mut s = Session::new();
    let mut ids = vec![];
    // The column 100..200 (the wide layer, and cells at each edge 60 apart), then one 60 past it.
    for (x, y, w) in [(100, 100, 100), (100, 200, 20), (180, 200, 20), (260, 200, 50)] {
        ids.push(NodeId(s.execute("shape.rectangle", &json!({"x":x,"y":y,"width":w,"height":60})).unwrap()["id"].as_u64().unwrap()));
    }
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let mut u = Ui::new(s);
    let p = u.app.to_screen(150., 230.);
    let output = u.frame_output(vec![Event::PointerMoved(p)]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::ResizeHorizontal, "the handle sits in the cells' gap");
    let z = u.app.session.ds().unwrap().view.zoom as f32;
    drag(&mut u, p, vec2(10. * z, 0.), true);
    let x0 = |i: usize| u.app.session.doc().unwrap().world_bounds(ids[i]).unwrap().x0;
    assert!(x0(2) > 180., "the pressed gap grew: {}", x0(2));
    assert!((x0(3) - x0(2) - 80.).abs() < 1e-6, "the next cell moved with it, keeping its gap");
    assert_eq!(x0(0), 100.);
}

/// Three 50 x 60 layers 30 apart along a row from (100, 100), or along a column.
fn line(vertical: bool) -> (Ui, Vec<NodeId>) {
    if !vertical {
        return scene(false);
    }
    let mut s = Session::new();
    let ids: Vec<NodeId> = (0..3)
        .map(|i| NodeId(s.execute("shape.rectangle", &json!({"x":100,"y":100+i*90,"width":50,"height":60})).unwrap()["id"].as_u64().unwrap()))
        .collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    (Ui::new(s), ids)
}
/// The centre of a layer's reorder ring on screen.
fn centre(u: &Ui, id: NodeId) -> Pos2 {
    let b = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    u.app.to_screen((b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5)
}
fn shift_click(u: &mut Ui, p: Pos2) {
    let m = Modifiers::SHIFT;
    u.frame_with(vec![Event::PointerMoved(p)], m);
    u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: m }], m);
    u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: m }], m);
    u.frame(vec![]);
}

#[test]
fn shift_marked_rings_drag_together_along_a_row_and_a_column_as_one_undo_step() {
    for vertical in [false, true] {
        let (mut u, ids) = line(vertical);
        let at = |u: &Ui, id| if vertical { xy(u, id).1 } else { xy(u, id).0 };
        let before = u.app.session.doc().unwrap().clone();
        let history = u.app.session.undo_depth().0;
        let (first, second, last) = (centre(&u, ids[0]), centre(&u, ids[1]), centre(&u, ids[2]));
        shift_click(&mut u, first);
        shift_click(&mut u, second);
        assert_eq!(u.app.session.selection(), ids, "marking keeps the selection");
        assert_eq!(u.app.session.doc().unwrap(), &before, "marking edits nothing");
        // Drag the first marked ring onto the last slot: both marked layers go, in their order.
        drag(&mut u, first, last - first, false);
        assert!(at(&u, ids[2]) < at(&u, ids[0]) && at(&u, ids[0]) < at(&u, ids[1]), "previewed while dragging");
        u.button(last, false);
        u.frame(vec![]);
        let step = if vertical { 90. } else { 80. };
        assert_eq!([at(&u, ids[2]), at(&u, ids[0]), at(&u, ids[1])], [100., 100. + step, 100. + 2. * step], "gaps kept");
        assert_eq!(u.app.session.selection(), ids);
        assert_eq!(u.app.session.undo_depth().0, history + 1);
        u.app.run("edit.undo", json!({}));
        assert_eq!(u.app.session.doc().unwrap(), &before);
    }
}

#[test]
fn escape_cancels_a_marked_block_drag_and_shift_click_unmarks() {
    let (mut u, ids) = line(false);
    let before = u.app.session.doc().unwrap().clone();
    let history = u.app.session.undo_depth().0;
    let (first, second, last) = (centre(&u, ids[0]), centre(&u, ids[1]), centre(&u, ids[2]));
    shift_click(&mut u, first);
    shift_click(&mut u, second);
    // Dragged by the second marked ring, the block still moves whole and in its order.
    drag(&mut u, second, last - second, false);
    assert!(xy(&u, ids[2]).0 < xy(&u, ids[0]).0 && xy(&u, ids[0]).0 < xy(&u, ids[1]).0);
    key(&mut u, Key::Escape);
    u.button(first, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
    assert_eq!(u.app.session.undo_depth().0, history);
    assert!(u.app.session.ds().unwrap().interaction.is_none());
    // Unmark the second: a drag of the first now moves it alone, as before marking.
    shift_click(&mut u, second);
    drag(&mut u, first, last - first, true);
    assert_eq!([xy(&u, ids[1]).0, xy(&u, ids[2]).0, xy(&u, ids[0]).0], [100., 180., 260.]);
}

#[test]
fn unmarked_rings_and_swapping_still_move_one_layer() {
    for swap in [false, true] {
        let (mut u, ids) = line(false);
        let (first, second, last) = (centre(&u, ids[0]), centre(&u, ids[1]), centre(&u, ids[2]));
        shift_click(&mut u, first);
        shift_click(&mut u, second);
        if swap {
            // Cmd/Ctrl swaps the dragged marked layer with the target only.
            let m = Modifiers::COMMAND;
            u.frame_with(vec![Event::PointerMoved(first)], m);
            u.frame_with(vec![Event::PointerButton { pos: first, button: egui::PointerButton::Primary, pressed: true, modifiers: m }], m);
            u.frame_with(vec![Event::PointerMoved(last)], m);
            u.frame_with(vec![Event::PointerButton { pos: last, button: egui::PointerButton::Primary, pressed: false, modifiers: m }], m);
            u.frame(vec![]);
            assert_eq!([xy(&u, ids[2]).0, xy(&u, ids[1]).0, xy(&u, ids[0]).0], [100., 180., 260.]);
        } else {
            // The unmarked ring drags its own layer, leaving the marked ones to close up.
            drag(&mut u, last, first - last, true);
            assert_eq!([xy(&u, ids[2]).0, xy(&u, ids[0]).0, xy(&u, ids[1]).0], [100., 180., 260.]);
        }
        assert_eq!(u.app.session.selection(), ids);
    }
}

#[test]
fn marks_lapse_when_the_selection_or_document_changes_and_do_not_come_back() {
    for leave in ["selection", "document"] {
        let (mut u, ids) = line(false);
        let (first, second, last) = (centre(&u, ids[0]), centre(&u, ids[1]), centre(&u, ids[2]));
        shift_click(&mut u, first);
        shift_click(&mut u, second);
        if leave == "selection" {
            u.app.session.execute("select.set", &json!({"ids":[ids[2]]})).unwrap();
            u.frame(vec![]);
            u.app.session.execute("select.set", &json!({"ids":ids})).unwrap();
        } else {
            u.app.run("file.new", json!({}));
            u.frame(vec![]);
            u.app.session.active = 0;
        }
        u.frame(vec![]);
        assert_eq!(u.app.session.selection(), ids);
        // Back on the same selection, the first ring drags its layer alone.
        drag(&mut u, first, last - first, true);
        assert_eq!([xy(&u, ids[1]).0, xy(&u, ids[2]).0, xy(&u, ids[0]).0], [100., 180., 260.], "after leaving the {leave}");
    }
}

#[test]
fn delete_removes_only_the_marked_layers_and_the_rest_close_up_in_one_undo_step() {
    for vertical in [false, true] {
        let (mut u, ids) = line(vertical);
        let at = |u: &Ui, id| if vertical { xy(u, id).1 } else { xy(u, id).0 };
        let before = u.app.session.doc().unwrap().clone();
        let history = u.app.session.undo_depth().0;
        let first = centre(&u, ids[0]);
        shift_click(&mut u, first);
        key(&mut u, Key::Delete);
        let doc = u.app.session.doc().unwrap();
        assert!(!doc.contains(ids[0]) && doc.contains(ids[1]) && doc.contains(ids[2]));
        let step = if vertical { 90. } else { 80. };
        assert_eq!([at(&u, ids[1]), at(&u, ids[2])], [100., 100. + step], "the gap closes from the start");
        assert_eq!(u.app.session.selection(), ids[1..]);
        assert_eq!(u.app.session.undo_depth().0, history + 1);
        u.app.run("edit.undo", json!({}));
        assert_eq!(u.app.session.doc().unwrap(), &before);
        // Without marks, Delete takes the whole selection as before.
        u.app.session.execute("select.set", &json!({"ids":ids})).unwrap();
        u.frame(vec![]);
        key(&mut u, Key::Delete);
        assert!(ids.iter().all(|id| !u.app.session.doc().unwrap().contains(*id)));
    }
}

#[test]
fn delete_while_a_marked_ring_is_held_changes_nothing() {
    let (mut u, ids) = line(false);
    let before = u.app.session.doc().unwrap().clone();
    let history = u.app.session.undo_depth().0;
    let first = centre(&u, ids[0]);
    shift_click(&mut u, first);
    // Well past the double-click window, so the press below starts a ring drag.
    u.advance_clock(10.0);
    u.frame(vec![Event::PointerMoved(first)]);
    u.button(first, true);
    assert!(u.app.session.ds().unwrap().interaction.is_some(), "the ring drag is under way");
    key(&mut u, Key::Delete);
    assert!(u.app.session.ds().unwrap().interaction.is_some(), "Delete leaves the gesture alone");
    assert_eq!(u.app.session.doc().unwrap(), &before, "and deletes nothing during it");
    key(&mut u, Key::Escape);
    u.button(first, false);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
    assert_eq!(u.app.session.undo_depth().0, history);
}
