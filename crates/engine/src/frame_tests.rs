//! Frame presets: placement beside existing frames, orientation swaps and sizes shared with the
//! prototype devices.

use serde_json::json;

use crate::Session;
use crate::params::id_of;

#[test]
fn presets_land_beside_existing_frames_and_swap_orientation() {
    let mut s = Session::new();
    let a = id_of(&s.execute("frame.create", &json!({"preset": "iPhone 16"})).unwrap()["id"]).unwrap();
    let ba = s.doc().unwrap().world_bounds(a).unwrap();
    assert_eq!((ba.width(), ba.height()), (393.0, 852.0));
    let view = s.ds().unwrap().view.clone();
    assert!((ba.center().x - view.cx).abs() <= 1.0 && (ba.center().y - view.cy).abs() <= 1.0, "first one in the view");
    let b = id_of(&s.execute("frame.create", &json!({"preset": "desktop"})).unwrap()["id"]).unwrap();
    let bb = s.doc().unwrap().world_bounds(b).unwrap();
    assert_eq!((bb.x0, bb.y0), (ba.x1 + 100.0, ba.y0), "to the right, top aligned");
    assert_eq!(s.doc().unwrap().node(b).unwrap().name, "Desktop");
    // Explicit positions still win.
    let c = id_of(&s.execute("frame.create", &json!({"preset": "A4", "x": 5, "y": 6})).unwrap()["id"]).unwrap();
    assert_eq!(s.doc().unwrap().world_bounds(c).unwrap().x0, 5.0);
    assert!(s.execute("frame.create", &json!({"preset": "Nope"})).is_err());
    // Swap orientation, one undo step.
    s.execute("frame.swapOrientation", &json!({"ids": [a]})).unwrap();
    let n = s.doc().unwrap().node(a).unwrap().clone();
    assert_eq!((n.width, n.height), (852.0, 393.0));
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().width, 393.0);
}

fn frame(s: &mut Session, x: f64, y: f64) -> figcraft_doc::NodeId {
    id_of(&s.execute("frame.create", &json!({"x": x, "y": y, "width": 200, "height": 100})).unwrap()["id"]).unwrap()
}

fn left(s: &Session, id: figcraft_doc::NodeId) -> f64 {
    s.doc().unwrap().world_bounds(id).unwrap().x0
}

/// The frame "+": a copy at the frame's spacing, its neighbours on the right pushed by the copy's
/// width plus that gap, the rest left alone, as one undo step.
#[test]
fn add_beside_copies_at_the_spacing_and_pushes_the_row() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let b = frame(&mut s, 240.0, 0.0);
    let c = frame(&mut s, 480.0, 50.0);
    let below = frame(&mut s, 240.0, 500.0);
    let rev = s.ds().unwrap().history.undo.len();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, copy), left(&s, a) + 200.0 + 40.0, "the copy sits at the 40 gap to its neighbour");
    assert_eq!(s.selection(), vec![copy]);
    assert!(s.doc().unwrap().node(copy).unwrap().children.is_empty());
    assert_eq!((left(&s, b), left(&s, c)), (480.0, 720.0), "the row moves by the copy's width plus the gap");
    assert_eq!(left(&s, below), 240.0, "a layer outside the row stays");
    assert_eq!(s.ds().unwrap().history.undo.len(), rev + 1, "one undo step");
    s.undo().unwrap();
    assert!(!s.doc().unwrap().contains(copy));
    assert_eq!((left(&s, b), left(&s, c)), (240.0, 480.0));
}

/// #4326: a gap that holds the copy takes it, at the row's spacing or centred, and nothing moves, so past a
/// locked neighbour too.
#[test]
fn add_beside_uses_a_wide_gap_on_the_right() {
    // The 200 wide frames of a row, the one copied, where its copy goes and how far the frames after it move.
    let rows: [(&str, &[f64], usize, f64, f64); 14] = [
        ("a wide gap: at the spacing further on", &[0.0, 1000.0, 1230.0], 0, 230.0, 0.0),
        ("a wide gap without another spacing", &[0.0, 1000.0], 0, 300.0, 0.0),
        ("a wide gap among wider ones", &[0.0, 1000.0, 1700.0], 1, 1300.0, 0.0),
        ("the place of a removed frame", &[0.1, 240.1, 720.1, 960.1], 1, 480.1, 0.0),
        ("the place of a removed frame among frames that touch", &[0.0, 400.0, 600.0], 0, 200.0, 0.0),
        ("a little less than the spacing further on", &[0.0, 550.0, 850.0], 0, 275.0, 0.0),
        ("less than half of it", &[0.0, 490.0, 790.0], 0, 245.0, 0.0),
        ("just enough on both sides", &[0.0, 240.0, 660.0], 1, 450.0, 0.0),
        ("just enough, off by rounding", &[12.05, 432.05, 732.05], 0, 222.05, 0.0),
        ("less than 10 on both sides", &[0.0, 416.0, 646.0], 0, 208.0, 0.0),
        ("only just enough", &[0.0, 240.0, 640.0], 1, 440.0, 0.0),
        ("an even row", &[0.0, 350.0, 700.0], 0, 350.0, 350.0),
        ("frames that touch", &[0.0, 200.0, 400.0], 0, 200.0, 200.0),
        ("frames that touch, off by rounding", &[16.17, 216.17, 416.17], 0, 216.17, 200.0),
    ];
    for (row, at, from, copy_at, moved) in rows {
        let mut s = Session::new();
        let frames: Vec<_> = at.iter().map(|x| frame(&mut s, *x, 0.0)).collect();
        // A note close to the frame doesn't set the spacing.
        s.execute("shape.rectangle", &json!({"x": at[from] - 28.0, "y": 10, "width": 20, "height": 20})).unwrap();
        // Nor does one that touches the next frame, where there is room for it.
        if copy_at + 400.0 < at[from + 1] {
            s.execute("shape.rectangle", &json!({"x": at[from + 1] - 20.0, "y": 10, "width": 20, "height": 20})).unwrap();
        }
        for locked in [false, true] {
            s.execute("node.set", &json!({"ids": frames[from + 1..], "props": {"locked": locked}})).unwrap();
            let done = s.execute("frame.addBeside", &json!({"id": frames[from]}));
            if locked && moved > 0.0 {
                assert!(done.is_err(), "{row}: a locked neighbour refuses the copy");
                continue;
            }
            let copy = left(&s, id_of(&done.expect(row)["id"]).unwrap());
            let after: Vec<_> = frames.iter().map(|f| left(&s, *f)).collect();
            s.undo().unwrap();
            assert!((copy - copy_at).abs() < 1e-6, "{row}: the copy is at {copy}");
            for (i, (now, was)) in after.iter().zip(at).enumerate() {
                let expected = if i > from { was + moved } else { *was };
                assert!((now - expected).abs() < 1e-6, "{row}: frame {i} is at {now}");
            }
        }
    }
}

/// #4326: other layers in the gap stay too: the copy takes the first clear part that holds it.
#[test]
fn add_beside_uses_the_clear_part_of_a_gap() {
    // (the rectangles of the row, the frames after the one at 0, the copy's place, how far the layers at most 600
    // past it move)
    type Layers<'a> = &'a [(f64, f64)];
    let rows: [(&str, Layers, &[f64], f64, f64); 10] = [
        ("one over the frame's edge", &[(150.0, 120.0)], &[650.0, 880.0], 300.0, 0.0),
        ("two over the edge", &[(150.0, 120.0), (190.0, 30.0)], &[650.0, 880.0], 300.0, 0.0),
        ("a note beside the frame", &[(210.0, 20.0)], &[650.0, 880.0], 260.0, 0.0),
        ("a note in the middle, room before it", &[(500.0, 20.0)], &[800.0, 1030.0], 230.0, 0.0),
        ("a note in the middle, room past it", &[(300.0, 20.0)], &[800.0, 1030.0], 350.0, 0.0),
        ("one over the edge, less than the spacing left", &[(150.0, 120.0)], &[500.0, 730.0], 285.0, 0.0),
        ("one that leaves too little", &[(150.0, 120.0)], &[450.0, 680.0], 300.0, 80.0),
        ("without another frame", &[(210.0, 20.0), (700.0, 50.0)], &[], 330.0, 0.0),
        ("a large layer: not past it", &[(240.0, 150.0)], &[1000.0], 240.0, 240.0),
        ("notes with no room between: past them", &[(210.0, 20.0), (300.0, 50.0)], &[], 450.0, 0.0),
    ];
    for (row, layers, next, copy_at, moved) in rows {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let mut others: Vec<_> = next.iter().map(|x| (frame(&mut s, *x, 0.0), *x)).collect();
        for (x, width) in layers {
            let made = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap();
            others.push((id_of(&made["id"]).unwrap(), *x));
        }
        let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).expect(row)["id"]).unwrap();
        assert_eq!(left(&s, copy), copy_at, "{row}: the copy");
        for (id, x) in others {
            assert_eq!(left(&s, id), if (copy_at..copy_at + 600.0).contains(&x) { x + moved } else { x }, "{row}: the layer at {x}");
        }
    }
}

/// #4326: where the row has to make room, only the layers past the copy move, by what is missing.
#[test]
fn add_beside_leaves_notes_before_the_copy_alone() {
    // (the notes of the row, the frames after the one at 0; with the notes unlocked the copy's place, how far the
    // frames move and how many notes, all before the copy, stay; the place and the move with them locked)
    type Row<'a> = (&'a str, &'a [(f64, f64)], &'a [f64], (f64, f64, usize), (f64, f64));
    let rows: [Row; 7] = [
        ("a note beside the frame", &[(210.0, 20.0)], &[420.0, 650.0], (240.0, 50.0, 1), (240.0, 50.0)),
        ("a note beside the next frame", &[(390.0, 20.0)], &[420.0, 650.0], (230.0, 50.0, 0), (420.0, 230.0)),
        ("one on both sides", &[(210.0, 20.0), (390.0, 20.0)], &[420.0, 650.0], (240.0, 60.0, 1), (420.0, 230.0)),
        ("an uneven split", &[(300.0, 20.0)], &[480.0, 710.0], (330.0, 80.0, 1), (330.0, 80.0)),
        ("a gap narrower than the frame", &[(210.0, 20.0)], &[350.0, 700.0], (350.0, 350.0, 1), (350.0, 350.0)),
        ("a narrow gap, a note beside the next frame", &[(325.0, 20.0)], &[350.0, 700.0], (350.0, 350.0, 0), (355.0, 355.0)),
        ("frames that touch", &[], &[200.0, 400.0], (200.0, 200.0, 0), (200.0, 200.0)),
    ];
    for (row, notes, next, unlocked, (locked_at, locked_move)) in rows {
        for locked in [false, true] {
            let (copy_at, moved, staying) = if locked { (locked_at, locked_move, notes.len()) } else { unlocked };
            let mut s = Session::new();
            let a = frame(&mut s, 0.0, 0.0);
            let frames: Vec<_> = next.iter().map(|x| (frame(&mut s, *x, 0.0), *x + moved)).collect();
            let mut layers = Vec::new();
            for (i, (x, width)) in notes.iter().enumerate() {
                let made = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20, "name": "note"})).unwrap();
                let note = id_of(&made["id"]).unwrap();
                s.execute("node.set", &json!({"id": note, "props": {"locked": locked}})).unwrap();
                layers.push((note, (i < staying).then_some(*x)));
            }
            let all: Vec<_> = frames.iter().map(|(id, _)| *id).chain(layers.iter().map(|(id, _)| *id)).collect();
            let before: Vec<_> = all.iter().map(|id| left(&s, *id)).collect();
            let done = s.execute("frame.addBeside", &json!({"id": a}));
            let copy = s.doc().unwrap().world_bounds(id_of(&done.expect(row)["id"]).unwrap()).unwrap();
            assert_eq!(copy.x0, copy_at, "{row}, notes locked {locked}: the copy");
            for (id, x) in frames.iter().map(|(id, x)| (*id, Some(*x))).chain(layers.iter().copied()) {
                let now = left(&s, id);
                assert!(x.is_none_or(|x| now == x), "{row}, notes locked {locked}: at {now}, not {x:?}");
                assert!(x.is_some() || now + 20.0 <= frames[0].1, "{row}: a note that moves stays before the next frame");
                assert!(copy.intersect(s.doc().unwrap().world_bounds(id).unwrap()).is_zero_area(), "{row}: under the copy");
            }
            s.undo().unwrap();
            let after: Vec<_> = all.iter().map(|id| left(&s, *id)).collect();
            assert_eq!(after, before, "{row}: one undo");
        }
    }
}

/// #4326: the copy goes before the next frame however narrow, past what sticks out of a note, and past a locked note
/// at the end of a narrow gap.
#[test]
fn add_beside_moves_the_next_frame_not_the_copy_past_it() {
    let layer = |s: &mut Session, command: &str, x: f64, width: f64| {
        id_of(&s.execute(command, &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap()["id"]).unwrap()
    };
    // (the note, whether it is locked, a layer that sticks out of it, the next frame, the copy's place)
    let rows = [
        ((380.0, 20.0), false, None, (420.0, 24.0), 300.0),
        ((380.0, 20.0), false, None, (420.0, 200.0), 300.0),
        ((210.0, 20.0), false, Some((225.0, 75.0)), (420.0, 200.0), 300.0),
        ((210.0, 85.0), true, None, (300.0, 200.0), 305.0),
        ((210.0, 85.0), false, None, (300.0, 200.0), 300.0),
    ];
    for ((x, width), locked, sticks_out, (next_x, next_width), copy_at) in rows {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let note = layer(&mut s, "frame.create", x, width);
        if let Some((x, width)) = sticks_out {
            let inside = layer(&mut s, "shape.rectangle", x, width);
            s.execute("node.reparent", &json!({"ids": [inside], "parent": note})).unwrap();
            s.execute("node.set", &json!({"id": note, "props": {"clip": false}})).unwrap();
        }
        let around = id_of(&s.execute("object.group", &json!({"ids": [note]})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": around, "props": {"locked": locked}})).unwrap();
        let next = layer(&mut s, "frame.create", next_x, next_width);
        let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
        let case = format!("a note at {x}, locked {locked}, with {sticks_out:?}, a frame at {next_x}");
        assert_eq!(left(&s, copy), copy_at, "{case}");
        assert!(left(&s, next) >= copy_at + 200.0, "{case}: the frame is past the copy");
        assert!(!locked || left(&s, around) == x, "{case}: the note stays");
    }
}

/// #4326: each frame past the copy moves only as far as it must: the gaps after it shrink to the row's spacing first,
/// so a locked one further on refuses nothing.
#[test]
fn add_beside_moves_each_frame_only_as_far_as_it_must() {
    // (the width of the frames, the frames of the row, the note, how far each frame moves): the one at 0 is copied.
    type Row<'a> = (f64, &'a [f64], Option<f64>, &'a [f64]);
    let rows: [Row; 11] = [
        (200.0, &[-230.0, 0.0, 480.0, 2000.0], Some(300.0), &[80.0, 0.0]),
        (200.0, &[-230.0, 0.0, 480.0, 790.0], Some(300.0), &[80.0, 0.0]),
        (200.0, &[-230.0, 0.0, 480.0, 780.0], Some(300.0), &[80.0, 10.0]),
        (200.0, &[-230.0, 0.0, 230.0, 460.0, 1000.0], None, &[230.0, 230.0, 0.0]),
        (200.0, &[-230.0, 0.0, 230.0, 660.0], None, &[230.0, 30.0]),
        (200.0, &[-230.0, 0.0, 200.0, 610.0], None, &[200.0, 0.0]),
        (200.0, &[0.0, 230.0, 600.0, 920.0], None, &[230.0, 90.0, 0.0]),
        (200.0, &[0.0, 240.0, 460.0, 690.0, 910.0], None, &[200.0, 200.0, 190.0, 190.0]),
        (1600.0, &[-1700.0, 0.0, 3199.0, 4899.0], None, &[201.0, 201.0]),
        (1600.0, &[0.0, 3199.0], None, &[201.0]),
        (1600.0, &[0.0, 3199.0, 5000.0], None, &[201.0, 100.0]),
    ];
    for (width, at, note, moves) in rows {
        for lock_the_rest in [false, true] {
            let mut s = Session::new();
            let mut made = |command: &str, x: f64, width: f64| {
                id_of(&s.execute(command, &json!({"x": x, "y": 0, "width": width, "height": 100})).unwrap()["id"]).unwrap()
            };
            let frames: Vec<_> = at.iter().map(|x| made("frame.create", *x, width)).collect();
            let note = note.map(|x| (made("shape.rectangle", x, 20.0), x));
            let copied = at.iter().position(|x| *x == 0.0).unwrap();
            for (rest, _) in frames[copied + 1..].iter().zip(moves).filter(|(_, by)| **by == 0.0) {
                s.execute("node.set", &json!({"id": rest, "props": {"locked": lock_the_rest}})).unwrap();
            }
            let copy = id_of(&s.execute("frame.addBeside", &json!({"id": frames[copied]})).unwrap()["id"]).unwrap();
            let now: Vec<_> = frames.iter().map(|f| left(&s, *f)).collect();
            let expected: Vec<_> = at[copied + 1..].iter().zip(moves).map(|(x, by)| x + by).collect();
            assert_eq!(now[copied + 1..], expected, "{at:?}, the rest locked {lock_the_rest}");
            assert_eq!(now[..=copied], at[..=copied], "{at:?}: the frames before stay");
            assert!(left(&s, copy) >= width && left(&s, copy) + width <= now[copied + 1], "{at:?}");
            assert!(note.is_none_or(|(note, x)| left(&s, note) == x), "{at:?}: the note stays");
            s.undo().unwrap();
            assert_eq!(frames.iter().map(|f| left(&s, *f)).collect::<Vec<_>>(), at, "one undo");
        }
    }
}

/// #4326: what sticks out of the frame copied sticks out of its copy too, and lands on nothing.
#[test]
fn add_beside_counts_what_sticks_out_of_the_copy() {
    // (the frames after the one at 0, what sticks out of that one, how far the next one moves)
    type Row<'a> = (&'a [f64], (f64, f64), f64);
    let rows: [Row; 7] = [
        (&[416.0, 646.0], (-12.0, 62.0), 0.0),
        (&[240.0, 480.0], (-12.0, 62.0), 240.0),
        (&[240.0, 480.0], (-60.0, 62.0), 260.0),
        (&[1000.0, 1230.0], (190.0, 60.0), 0.0),
        (&[480.0, 710.0], (190.0, 60.0), 50.0),
        (&[442.0, 672.0], (-12.0, 62.0), 0.0),
        (&[], (-150.0, 60.0), 0.0),
    ];
    for (next, (x, width), moved) in rows {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let frames: Vec<_> = next.iter().map(|x| frame(&mut s, *x, 0.0)).collect();
        let layer = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap();
        s.execute("node.reparent", &json!({"ids": [layer["id"]], "parent": a})).unwrap();
        s.execute("node.set", &json!({"id": a, "props": {"clip": false}})).unwrap();
        let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
        let of = |id| s.doc().unwrap().world_bounds(id).unwrap();
        let case = format!("{next:?}, a layer at {x}: the copy at {}", left(&s, copy));
        let own = of(s.doc().unwrap().node(copy).unwrap().children[0]);
        for other in frames.iter().copied().chain([a, id_of(&layer["id"]).unwrap()]) {
            assert!(of(other).intersect(of(copy)).is_zero_area() && of(other).intersect(own).is_zero_area(), "{case}");
        }
        assert_eq!(frames.first().map(|f| left(&s, *f)), next.first().map(|x| x + moved), "{case}");

        // Nothing sticks out of an empty frame.
        s.undo().unwrap();
        s.execute("frame.addBeside", &json!({"id": a, "empty": true})).unwrap();
        assert!(frames.first().map(|f| left(&s, *f)) <= next.first().map(|x| x + moved), "{case}: an empty frame");
    }
}

/// #4326: a locked layer refuses the copy only where nothing else makes room.
#[test]
fn add_beside_finds_the_room_a_locked_layer_leaves() {
    // (the frames after the one at 0, the last one locked; a layer that sticks out of the last; whether there is room)
    type Row<'a> = (&'a [f64], Option<f64>, bool);
    let rows: [Row; 6] = [
        (&[420.0, 2000.0], Some(210.0), true),
        (&[300.0, 870.0], None, true),
        (&[230.0, 670.0], None, true),
        (&[390.0, 795.0], None, true),
        (&[230.0, 610.0], None, false),
        (&[390.0], None, false),
    ];
    for (at, child, has_room) in rows {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let frames: Vec<_> = at.iter().map(|x| frame(&mut s, *x, 0.0)).collect();
        let last = *frames.last().unwrap();
        if let Some(x) = child {
            let layer = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": 20, "height": 20})).unwrap();
            s.execute("node.reparent", &json!({"ids": [layer["id"]], "parent": last})).unwrap();
        }
        s.execute("node.set", &json!({"id": last, "props": {"clip": false, "locked": true}})).unwrap();
        let done = s.execute("frame.addBeside", &json!({"id": a}));
        assert_eq!(done.is_ok(), has_room, "{at:?}: {done:?}");
        let Ok(made) = done else { continue };
        let copy = left(&s, id_of(&made["id"]).unwrap());
        assert!(copy >= child.map_or(200.0, |x| x + 20.0) && copy + 200.0 <= left(&s, frames[0]), "{at:?}: the copy at {copy}");
        assert!(left(&s, frames[0]) + 200.0 <= left(&s, last), "{at:?}");
        assert_eq!(left(&s, last), at[at.len() - 1], "{at:?}: the locked one stays");
    }
}

/// #4326: what moves never lands on a layer of another row that reaches into this one, nor does the copy.
#[test]
fn add_beside_moves_nothing_onto_another_rows_layer() {
    // (the frames after the one at 0, a layer that sticks out of the first, one of the other row, and one over the
    // copied frame's edge)
    type Row<'a> = (&'a [f64], Option<(f64, f64)>, (f64, f64), Option<(f64, f64)>);
    let rows: [Row; 3] = [
        (&[490.0], Some((205.0, 30.0)), (240.0, 60.0), None),
        (&[300.0], None, (650.0, 50.0), None),
        (&[], None, (460.0, 40.0), Some((150.0, 100.0))),
    ];
    for (at, child, other, over) in rows {
        let mut s = Session::new();
        frame(&mut s, -230.0, 0.0);
        let a = frame(&mut s, 0.0, 0.0);
        let below = frame(&mut s, 3000.0, 500.0);
        let mut boxes: Vec<_> = at.iter().map(|x| frame(&mut s, *x, 0.0)).collect();
        let owner = boxes.first().copied();
        for ((x, width), parent) in child.map(|c| (c, owner)).into_iter().chain([(other, Some(below))]).chain(over.map(|o| (o, None))) {
            let layer = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap();
            let layer = id_of(&layer["id"]).unwrap();
            if let Some(parent) = parent {
                s.execute("node.reparent", &json!({"ids": [layer], "parent": parent})).unwrap();
                s.execute("node.set", &json!({"id": parent, "props": {"clip": false}})).unwrap();
            }
            boxes.push(layer);
        }
        boxes.push(id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap());
        let rects: Vec<_> = boxes.iter().map(|id| s.doc().unwrap().world_bounds(*id).unwrap()).collect();
        for (i, p) in rects.iter().enumerate() {
            assert!(rects.iter().skip(i + 1).all(|q| p.intersect(*q).width() < 1e-6), "{at:?}: {rects:?}");
        }
    }
}

/// #4326: a tall frame that moves and what sticks out above or below a copy clear the layers of the other rows, but
/// go no further for it than the frame's width and the gap beside it.
#[test]
fn add_beside_clears_the_rows_above_and_below() {
    // (the box of the layer below or above, what sticks out of the copied frame, how far the tall frame and the next
    // one move)
    type Case = ([f64; 4], Option<[f64; 4]>, [f64; 2]);
    let cases: [Case; 8] = [
        ([580.0, 150.0, 100.0, 100.0], None, [330.0, 330.0]),
        ([580.0, 310.0, 100.0, 100.0], None, [110.0, 110.0]),
        ([400.0, 250.0, 200.0, 100.0], None, [110.0, 110.0]),
        ([-100.0, 150.0, 100.0, 100.0], Some([50.0, 120.0, 100.0, 40.0]), [110.0, 110.0]),
        ([300.0, 150.0, 40.0, 100.0], Some([50.0, 120.0, 100.0, 40.0]), [170.0, 170.0]),
        ([300.0, -150.0, 40.0, 100.0], Some([50.0, -100.0, 100.0, 40.0]), [170.0, 170.0]),
        ([580.0, 150.0, 2000.0, 100.0], None, [110.0, 110.0]),
        ([210.0, 150.0, 2000.0, 100.0], Some([50.0, 120.0, 100.0, 40.0]), [110.0, 110.0]),
    ];
    for ([x, y, width, height], child, moved) in cases {
        for locked in [true, false] {
            let mut s = Session::new();
            let a = frame(&mut s, 0.0, 0.0);
            let next = [350.0, 580.0].map(|x| frame(&mut s, x, 0.0));
            s.execute("node.set", &json!({"id": next[0], "props": {"height": 300}})).unwrap();
            let other = s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
            s.execute("node.set", &json!({"id": other["id"], "props": {"locked": locked}})).unwrap();
            if let Some([x, y, width, height]) = child {
                let layer = s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
                s.execute("node.reparent", &json!({"ids": [layer["id"]], "parent": a})).unwrap();
                s.execute("node.set", &json!({"id": a, "props": {"clip": false}})).unwrap();
            }
            let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
            let by = [left(&s, next[0]) - 350.0, left(&s, next[1]) - 580.0];
            assert_eq!(by, moved, "past a layer at {x}, {y}, locked {locked}, with {child:?}: the copy at {}", left(&s, copy));
        }
    }
}

/// #4326: a clear place takes the copy when the usual one is past the limit, and nothing moves.
#[test]
fn add_beside_takes_a_nearer_place_clear_of_the_other_rows() {
    // (the notes and the frame after the one copied, the layer below, what else sticks out of that frame, where the copy
    // goes)
    type Case<'a> = (&'a [[f64; 4]], [f64; 4], Option<[f64; 4]>, f64);
    let row: [[f64; 4]; 2] = [[210.0, 10.0, 20.0, 20.0], [700.0, 0.0, 200.0, 100.0]];
    let cases: [Case; 5] = [
        (&row, [385.0, 120.0, 15.0, 40.0], None, 235.0),
        (&row, [500.0, 120.0, 15.0, 40.0], None, 330.0),
        (&[], [400.0, 120.0, 100.0, 40.0], None, 250.0),
        (&[], [250.0, 120.0, 100.0, 40.0], None, 300.0),
        (&[], [500.0, 120.0, 20.0, 40.0], Some([150.0, 10.0, 160.0, 20.0]), 350.0),
    ];
    for (after, below, sticking_out, place) in cases {
        for locked in [true, false] {
            let mut s = Session::new();
            let a = frame(&mut s, 0.0, 0.0);
            let layer = |s: &mut Session, [x, y, width, height]: [f64; 4]| {
                let kind = if height == 100.0 { "frame.create" } else { "shape.rectangle" };
                id_of(&s.execute(kind, &json!({"x": x, "y": y, "width": width, "height": height})).unwrap()["id"]).unwrap()
            };
            for child in [Some([50.0, 120.0, 100.0, 40.0]), sticking_out].into_iter().flatten() {
                let child = layer(&mut s, child);
                s.execute("node.reparent", &json!({"ids": [child], "parent": a})).unwrap();
            }
            s.execute("node.set", &json!({"id": a, "props": {"clip": false}})).unwrap();
            let others: Vec<_> = after.iter().chain([&below]).map(|r| (layer(&mut s, *r), r[0])).collect();
            for (id, _) in &others {
                s.execute("node.set", &json!({"id": id, "props": {"locked": locked}})).unwrap();
            }
            let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
            assert_eq!(left(&s, copy), place, "beside {after:?}, above {below:?}, locked {locked}");
            assert!(others.iter().all(|(id, x)| left(&s, *id) == *x), "nothing moves beside {after:?}, above {below:?}");
        }
    }
}

/// #4326: the copy stops before a locked note where what sticks out below it lands past the note, and the frame there
/// makes room for that.
#[test]
fn add_beside_puts_what_sticks_out_past_a_locked_note() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let mut layer = |x: f64, y: f64, width: f64, height: f64| {
        id_of(&s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": width, "height": height})).unwrap()["id"]).unwrap()
    };
    let (child, note, next) = (layer(240.0, 120.0, 50.0, 40.0), layer(480.0, 10.0, 30.0, 180.0), layer(540.0, 0.0, 200.0, 230.0));
    s.execute("node.reparent", &json!({"ids": [child], "parent": a})).unwrap();
    s.execute("node.set", &json!({"id": a, "props": {"clip": false}})).unwrap();
    s.execute("node.set", &json!({"id": note, "props": {"locked": true}})).unwrap();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert!(left(&s, copy) + 200.0 <= 480.0, "the copy ends before the note: {}", left(&s, copy));
    let copied_child = left(&s, copy) + 240.0;
    assert!(copied_child >= 510.0 && copied_child + 50.0 <= left(&s, next), "{copied_child}, next at {}", left(&s, next));
}

/// #4326: what sticks out to the left of a frame that moves may stay before the copy, but never lands on it, on the
/// frame beside it or on a note.
#[test]
fn add_beside_counts_what_sticks_out_to_the_left_where_it_lands() {
    // (the layer that sticks out, how far the row moves for it)
    for (child, push) in [(-200.0, 70.0), (-130.0, 70.0), (-60.0, 520.0), (240.0, 220.0)] {
        for locked in [false, true] {
            let mut s = Session::new();
            let a = frame(&mut s, 0.0, 0.0);
            let next = [frame(&mut s, 420.0, 0.0), frame(&mut s, 650.0, 0.0)];
            let layer = |s: &mut Session, x: f64, width: f64| {
                id_of(&s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap()["id"]).unwrap()
            };
            let note = layer(&mut s, 210.0, 20.0);
            s.execute("node.set", &json!({"id": note, "props": {"locked": locked}})).unwrap();
            let out = layer(&mut s, child, 50.0);
            s.execute("node.reparent", &json!({"ids": [out], "parent": next[0]})).unwrap();
            s.execute("node.set", &json!({"id": next[0], "props": {"clip": false}})).unwrap();
            let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
            let case = format!("a layer at {child}, the note locked {locked}: the copy at {}", left(&s, copy));
            let boxes = |s: &Session, id| s.doc().unwrap().world_bounds(id).unwrap();
            for still in [a, copy, note] {
                assert!(boxes(&s, out).intersect(boxes(&s, still)).is_zero_area(), "{case}: under what sticks out");
            }
            assert!(left(&s, next[0]) - 420.0 <= push, "{case}: moved to {}", left(&s, next[0]));
            assert_eq!(left(&s, next[1]) - left(&s, next[0]), 230.0, "{case}");
            assert!(!locked || left(&s, note) == 210.0, "{case}");
            s.undo().unwrap();
            assert_eq!((left(&s, next[0]), left(&s, out)), (420.0, child), "{case}: one undo");
        }
    }
}

/// Past a locked note at the end of a narrow gap, the copy still clears what sticks out of a frame below.
#[test]
fn add_beside_past_a_locked_note_clears_a_layer_that_sticks_out() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let note = s.execute("shape.rectangle", &json!({"x": 340, "y": 10, "width": 90, "height": 20})).unwrap();
    s.execute("node.set", &json!({"id": note["id"], "props": {"locked": true}})).unwrap();
    let next = frame(&mut s, 350.0, 0.0);
    let below = frame(&mut s, 1000.0, 500.0);
    s.execute("node.set", &json!({"id": below, "props": {"clip": false}})).unwrap();
    let layer = s.execute("shape.rectangle", &json!({"x": 550, "y": 10, "width": 100, "height": 20})).unwrap();
    s.execute("node.reparent", &json!({"ids": [layer["id"]], "parent": below})).unwrap();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert!(left(&s, copy) > 650.0 && left(&s, next) >= left(&s, copy) + 200.0, "{} {}", left(&s, copy), left(&s, next));
}

/// #4326: beside a section the copy doesn't jump over it, and a locked frame further on takes the roomy part of
/// the gap before a tight one.
#[test]
fn add_beside_stops_at_a_section_and_prefers_a_roomy_part() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let section = s.execute("node.create", &json!({"type": "section", "x": 300, "y": 0, "width": 50, "height": 100})).unwrap();
    frame(&mut s, 1000.0, 0.0);
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert!(left(&s, copy) < left(&s, id_of(&section["id"]).unwrap()), "before the section");

    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    s.execute("shape.rectangle", &json!({"x": 405, "y": 10, "width": 20, "height": 20})).unwrap();
    let locked = frame(&mut s, 900.0, 0.0);
    s.execute("node.set", &json!({"ids": [locked], "props": {"locked": true}})).unwrap();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert_eq!((left(&s, copy), left(&s, locked)), (525.0, 900.0));
}

/// With Alt (`empty`): an empty frame of the same size; a frame alone takes the default 100 gap,
/// one with only a left neighbour takes that gap.
#[test]
fn add_beside_empty_makes_a_frame_of_the_same_size() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})).unwrap();
    let made = id_of(&s.execute("frame.addBeside", &json!({"id": a, "empty": true})).unwrap()["id"]).unwrap();
    let n = s.doc().unwrap().node(made).unwrap().clone();
    assert!(matches!(n.kind, figcraft_doc::NodeKind::Frame) && n.children.is_empty());
    assert_eq!((n.width, n.height), (200.0, 100.0));
    assert_eq!(left(&s, made), 300.0, "alone, the 100 gap");
    frame(&mut s, 0.0, 1000.0);
    let last = frame(&mut s, 260.0, 1000.0);
    let next = id_of(&s.execute("frame.addBeside", &json!({"id": last})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, next), 520.0, "only a left neighbour: its 60 gap");
}

/// Only a frame placed on the page takes a "+".
#[test]
fn add_beside_refuses_other_layers() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let inner = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": a})).unwrap()["id"]).unwrap();
    let r = id_of(&s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 20, "height": 20})).unwrap()["id"]).unwrap();
    assert!(s.execute("frame.addBeside", &json!({"id": inner})).is_err());
    assert!(s.execute("frame.addBeside", &json!({"id": r})).is_err());
    assert!(s.execute("frame.addBeside", &json!({"ids": [a, r]})).is_err());
}

/// A hidden layer neither sets the spacing nor moves; a locked one in the way refuses the "+",
/// changing nothing.
#[test]
fn add_beside_leaves_hidden_and_locked_layers_alone() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let hidden = frame(&mut s, 220.0, 0.0);
    s.execute("node.set", &json!({"ids": [hidden], "props": {"visible": false}})).unwrap();
    let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
    assert_eq!(left(&s, copy), 300.0, "the hidden layer's 20 gap is not the spacing");
    assert_eq!(left(&s, hidden), 220.0, "the hidden layer stays");
    let locked = frame(&mut s, 600.0, 0.0);
    s.execute("node.set", &json!({"ids": [locked], "props": {"locked": true}})).unwrap();
    let count = |s: &Session| s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len();
    let (n, at) = (count(&s), left(&s, copy));
    assert!(s.execute("frame.addBeside", &json!({"id": a, "empty": true})).is_err());
    assert_eq!((count(&s), left(&s, copy), left(&s, locked)), (n, at, 600.0), "refused, nothing made or moved");
}

/// With Alt beside a turned frame, the empty frame has the frame's size and turn, and doesn't
/// overlap the pushed neighbour.
#[test]
fn add_beside_empty_keeps_a_turned_frames_size_and_turn() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    s.execute("node.set", &json!({"ids": [a], "props": {"rotation": 90}})).unwrap();
    let ba = s.doc().unwrap().world_bounds(a).unwrap();
    let next = frame(&mut s, ba.x1 + 40.0, ba.y0);
    let made = id_of(&s.execute("frame.addBeside", &json!({"id": a, "empty": true})).unwrap()["id"]).unwrap();
    let doc = s.doc().unwrap();
    let (na, nm) = (doc.node(a).unwrap(), doc.node(made).unwrap());
    assert_eq!((nm.width, nm.height), (na.width, na.height), "the frame's own size");
    let (bm, bn) = (doc.world_bounds(made).unwrap(), doc.world_bounds(next).unwrap());
    assert_eq!((bm.width(), bm.height(), bm.y0), (ba.width(), ba.height(), ba.y0), "and its turn");
    assert_eq!(bm.x0 - ba.x1, 40.0);
    assert_eq!(bn.x0 - bm.x1, 40.0, "the neighbour sits the gap past it");
}

/// A layer that starts beside the frame but reaches into the new frame's place stays, so the
/// "+" is refused instead of putting a frame over it.
#[test]
fn add_beside_refuses_when_a_staying_layer_reaches_into_the_place() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, 0.0);
    let wide = id_of(&s.execute("shape.rectangle", &json!({"x": 150, "y": 20, "width": 200, "height": 20})).unwrap()["id"]).unwrap();
    let n = s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len();
    assert!(s.execute("frame.addBeside", &json!({"id": a})).is_err());
    assert_eq!(s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len(), n);
    assert_eq!(left(&s, wide), 150.0);
}

/// #1691: the iPhone 17 family is there, and a preset named like a prototype device has its size.
#[test]
fn presets_keep_the_sizes_of_the_prototype_devices() {
    use crate::cmd::create::FRAME_PRESETS;
    use figcraft_doc::proto::PrototypeSettings;
    let mut s = Session::new();
    for (name, size) in
        [("iPhone 17", (402.0, 874.0)), ("iPhone 17 Pro", (402.0, 874.0)), ("iPhone 17 Pro Max", (440.0, 956.0)), ("iPhone Air", (420.0, 912.0))]
    {
        let id = id_of(&s.execute("frame.create", &json!({"preset": name})).unwrap()["id"]).unwrap();
        let n = s.doc().unwrap().node(id).unwrap();
        assert_eq!((n.name.as_str(), n.width, n.height), (name, size.0, size.1));
    }
    let shared = FRAME_PRESETS.iter().filter_map(|p| Some((p, PrototypeSettings::DEVICES.iter().find(|d| d.name == p.1)?)));
    let mut n = 0;
    for ((_, name, w, h), device) in shared {
        assert_eq!((*w, *h), (device.width, device.height), "{name}");
        n += 1;
    }
    assert!(n >= 8, "{n} presets are devices");
}

/// #4326: a layer that sticks out of a frame that doesn't clip is in the way of the copy too.
#[test]
fn add_beside_goes_past_layers_that_stick_out_of_frames() {
    // (the frame the layer is in, its place and width on the page, the frames after the one at 0,
    // the copy's place, how far those frames move)
    type Row<'a> = (&'a str, usize, (f64, f64), &'a [f64], f64, f64);
    let rows: [Row; 9] = [
        ("out of the next frame, room past it", 1, (250.0, 100.0), &[1000.0, 1230.0], 380.0, 0.0),
        ("out of the next frame, room before it", 1, (700.0, 100.0), &[1000.0, 1230.0], 230.0, 0.0),
        ("out of the next frame's left edge", 1, (900.0, 150.0), &[1000.0, 1230.0], 230.0, 0.0),
        ("out of the last frame", 2, (250.0, 100.0), &[1000.0, 1230.0], 380.0, 0.0),
        ("out of the frame copied", 0, (150.0, 100.0), &[1000.0, 1230.0], 280.0, 0.0),
        ("out of the frame copied, a tight gap", 0, (150.0, 100.0), &[230.0, 460.0], 280.0, 300.0),
        ("out of the frame copied, nothing on its right", 0, (150.0, 200.0), &[], 450.0, 0.0),
        ("out of the next frame, a tight gap", 1, (210.0, 100.0), &[230.0, 460.0], 230.0, 230.0),
        ("over the frame copied", 1, (100.0, 200.0), &[230.0, 460.0], 230.0, 330.0),
    ];
    for (row, owner, (x, width), next, copy_at, moved) in rows {
        for (clip, hidden, below) in [(false, false, false), (true, false, false), (false, true, false), (false, false, true)] {
            let mut s = Session::new();
            let frames: Vec<_> = [0.0].iter().chain(next).map(|x| frame(&mut s, *x, 0.0)).collect();
            let plain = {
                let copy = id_of(&s.execute("frame.addBeside", &json!({"id": frames[0]})).unwrap()["id"]).unwrap();
                let places = (left(&s, copy), next.first().map(|_| left(&s, frames[1])));
                s.undo().unwrap();
                places
            };
            let y = if below { 5_000.0 } else { 10.0 };
            let out = s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": width, "height": 20})).unwrap();
            let out = id_of(&out["id"]).unwrap();
            s.execute("node.reparent", &json!({"ids": [out], "parent": frames[owner]})).unwrap();
            s.execute("node.set", &json!({"id": out, "props": {"visible": !hidden}})).unwrap();
            s.execute("node.set", &json!({"id": frames[owner], "props": {"clip": clip}})).unwrap();
            assert_eq!(left(&s, out), x);

            let copy = id_of(&s.execute("frame.addBeside", &json!({"id": frames[0]})).unwrap()["id"]).unwrap();
            let places = (left(&s, copy), next.first().map(|_| left(&s, frames[1])));
            let shows = !clip && !hidden && !below;
            let expected = if shows { (copy_at, next.first().map(|x| x + moved)) } else { plain };
            assert_eq!(places, expected, "{row}: clip {clip}, hidden {hidden}, below the row {below}");
            let (copy, out) = (s.doc().unwrap().world_bounds(copy).unwrap(), s.doc().unwrap().world_bounds(out).unwrap());
            assert!(!shows || copy.intersect(out).is_zero_area(), "{row}: {copy:?} over {out:?}");
        }
    }
}

/// What shows of a masked layer that sticks out is in the way, and all of a shown mask.
#[test]
fn add_beside_counts_what_a_mask_shows_past_a_frame() {
    for (shown, in_group, copy_at) in [(false, false, 300.0), (true, false, 300.0), (false, true, 300.0), (true, true, 300.0)] {
        let mut s = Session::new();
        let (a, b) = (frame(&mut s, 0.0, 0.0), frame(&mut s, 1000.0, 0.0));
        let mut rect = |x: f64, width: f64| {
            let made = s.execute("shape.rectangle", &json!({"x": x, "y": 10, "width": width, "height": 20})).unwrap();
            id_of(&made["id"]).unwrap()
        };
        let (mask, photo) = (rect(940.0, 100.0), rect(210.0, 900.0));
        s.execute("object.mask", &json!({"ids": [mask, photo]})).unwrap();
        s.execute("node.set", &json!({"id": mask, "props": {"showMask": shown}})).unwrap();
        let group = s.doc().unwrap().node(photo).unwrap().parent.unwrap();
        let ids = if in_group { vec![group] } else { vec![mask, photo] };
        s.execute("node.reparent", &json!({"ids": ids, "parent": b})).unwrap();
        s.execute("node.set", &json!({"id": b, "props": {"clip": false}})).unwrap();
        let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
        assert_eq!((left(&s, copy), left(&s, b)), (copy_at, 1000.0), "mask shown {shown}, in a group {in_group}");
    }
}

/// A shown mask that sticks out, a layer out of a section, and one out of a frame in a group or below the row.
#[test]
fn add_beside_goes_past_what_sticks_out_of_any_container() {
    // (what holds the layer at 450 to 550, whether that layer is in the way)
    for (holder, counts) in [
        ("frame", true),
        ("shown mask", true),
        ("section", true),
        ("closed section", false),
        ("inner closed section", false),
        ("grouped frame", true),
        ("frame below", true),
    ] {
        let mut s = Session::new();
        let a = frame(&mut s, 0.0, 0.0);
        let below = if holder == "frame below" { 500.0 } else { 0.0 };
        let kind = if holder.ends_with("section") { "section" } else { "frame" };
        let made = s.execute("node.create", &json!({"type": kind, "x": 1000, "y": below, "width": 200, "height": 100})).unwrap();
        let container = id_of(&made["id"]).unwrap();
        let made = s.execute("shape.rectangle", &json!({"x": 450, "y": 10, "width": 100, "height": 20})).unwrap();
        let layer = id_of(&made["id"]).unwrap();
        s.execute("node.reparent", &json!({"ids": [layer], "parent": container})).unwrap();
        s.execute("node.set", &json!({"id": layer, "props": {"isMask": holder == "shown mask", "showMask": holder == "shown mask"}})).unwrap();
        if kind == "frame" {
            s.execute("node.set", &json!({"id": container, "props": {"clip": false}})).unwrap();
        }
        if holder == "inner closed section" {
            let outer = s.execute("node.create", &json!({"type": kind, "x": 1000, "y": below, "width": 200, "height": 100})).unwrap();
            s.execute("node.reparent", &json!({"ids": [container], "parent": outer["id"]})).unwrap();
        }
        if holder.ends_with("closed section") {
            s.doc_mut().unwrap().get_mut(container).unwrap().kind = figcraft_doc::NodeKind::Section { contents_hidden: true };
        }
        if holder == "grouped frame" {
            s.execute("object.group", &json!({"ids": [container]})).unwrap();
        }
        let copy = id_of(&s.execute("frame.addBeside", &json!({"id": a})).unwrap()["id"]).unwrap();
        assert_eq!(left(&s, copy), if counts { 225.0 } else { 300.0 }, "{holder}");
    }
}
