use crate::Session;
use crate::selection_spacing::{gaps, selection_spacing};
use figcraft_doc::NodeId;
use serde_json::json;

fn rect(s: &mut Session, x: f64, y: f64, w: f64, h: f64, parent: Option<NodeId>) -> NodeId {
    NodeId(s.execute("shape.rectangle", &json!({"x":x,"y":y,"width":w,"height":h,"parent":parent})).unwrap()["id"].as_u64().unwrap())
}
fn xy(s: &Session, id: NodeId) -> (f64, f64) {
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0)
}

#[test]
fn rows_columns_and_grids_keep_track_contents_and_sizes() {
    let mut s = Session::new();
    // Unequal widths, left-aligned columns. The column widths are 50 and 80; gaps 30 and 20.
    let a = rect(&mut s, 100., 100., 50., 40., None);
    let b = rect(&mut s, 180., 100., 80., 40., None);
    let c = rect(&mut s, 100., 160., 30., 60., None);
    let d = rect(&mut s, 180., 160., 40., 60., None);
    let ids = [a, b, c, d];
    let layout = selection_spacing(s.doc().unwrap(), &ids);
    assert_eq!(layout.horizontal.unwrap().value, Some(30.));
    assert_eq!(layout.vertical.unwrap().value, Some(20.));
    s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":12,"vertical":25})).unwrap();
    assert_eq!(xy(&s, a), (100., 100.));
    assert_eq!(xy(&s, b), (162., 100.));
    assert_eq!(xy(&s, c), (100., 165.));
    assert_eq!(xy(&s, d), (162., 165.));

    assert_eq!(s.doc().unwrap().node(d).unwrap().width, 40.);
    s.undo().unwrap();
    assert_eq!(xy(&s, d), (180., 160.));
    s.redo().unwrap();
    assert_eq!(xy(&s, d), (162., 165.));
    s.begin_interaction("Spacing").unwrap();
    s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":22,"fromGesture":true})).unwrap();
    s.execute("arrange.spacing", &json!({"ids":ids,"vertical":35,"fromGesture":true})).unwrap();
    assert_eq!(xy(&s, d), (172., 175.), "the unrequested axis keeps the earlier edit");
    s.commit_interaction().unwrap();
}

#[test]
fn mixed_gaps_normalize_and_fractional_negative_gaps_are_supported() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    let c = rect(&mut s, 160., 0., 50., 40., None);
    assert_eq!(selection_spacing(s.doc().unwrap(), &[a, b, c]).horizontal.unwrap().value, None);
    s.execute("arrange.spacing", &json!({"ids":[a,b,c],"horizontal":-5.5})).unwrap();
    assert_eq!(xy(&s, b), (44.5, 0.));
    assert_eq!(xy(&s, c), (89., 0.));
    assert_eq!(selection_spacing(s.doc().unwrap(), &[a, b, c]).horizontal.unwrap().value, Some(-5.5));
}

/// A wide layer under a row, lined up with the row's first or last layer, joins that layer's
/// column, which then reaches over the rest of the row: the columns have no one gap to make
/// uniform, so that is refused and leaves the row alone. The row's own gaps are still there, each
/// layer to the next, and one of them can be set alone.
#[test]
fn a_column_reaching_over_the_next_keeps_the_gaps_of_its_rows() {
    // Lined up with the first layer, the last, or (one unit wider) with none of them.
    for (x, w) in [(0., 210.), (-60., 270.), (-60., 271.)] {
        let mut s = Session::new();
        let row: Vec<_> = [0., 80., 160.].into_iter().map(|x| rect(&mut s, x, 0., 50., 60., None)).collect();
        let wide = rect(&mut s, x, 100., w, 60., None);
        let ids = [row.as_slice(), &[wide]].concat();
        let layout = selection_spacing(s.doc().unwrap(), &ids);
        assert!(layout.horizontal.is_none(), "wide layer at {x}");
        assert!(layout.vertical.is_some(), "wide layer at {x}");
        assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":40})).is_err());
        let xs: Vec<_> = row.iter().map(|id| xy(&s, *id).0).collect();
        assert_eq!(xs, [0., 80., 160.]);

        let pairs: Vec<_> = gaps(s.doc().unwrap(), &ids, false).iter().map(|g| (g.before, g.after, g.value())).collect();
        assert_eq!(pairs, [(row[0], row[1], 30.), (row[1], row[2], 30.)], "wide layer at {x}");
        s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":45,"between":[row[0],row[1]]})).unwrap();
        let xs: Vec<_> = row.iter().map(|id| xy(&s, *id).0).collect();
        assert_eq!(xs, [0., 95., 175.], "the gap after it is kept");
        assert_eq!(xy(&s, wide).0, x, "the wide layer starts before the gap and stays");
    }
}

/// With mixed gaps, setting one gap moves what lies past it and keeps the others; layers that
/// aren't neighbours along the axis, or a pair with both axes, are refused.
#[test]
fn one_gap_is_set_alone_and_only_between_neighbours() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    let c = rect(&mut s, 160., 0., 50., 40., None);
    s.execute("arrange.spacing", &json!({"ids":[a,b,c],"horizontal":10,"between":[b,c]})).unwrap();
    assert_eq!([xy(&s, a).0, xy(&s, b).0, xy(&s, c).0], [0., 70., 130.]);
    for args in [
        json!({"ids":[a,b,c],"horizontal":10,"between":[a,c]}),
        json!({"ids":[a,b,c],"vertical":10,"between":[a,b]}),
        json!({"ids":[a,b,c],"horizontal":10,"vertical":10,"between":[a,b]}),
        json!({"ids":[a,b,c],"horizontal":10,"between":[a]}),
        json!({"ids":[a,b,c],"horizontal":10,"between":[a,null,b]}),
        json!({"ids":[a,b,c],"horizontal":10,"between":[a,"b"]}),
    ] {
        assert!(s.execute("arrange.spacing", &args).is_err(), "{args}");
    }
    assert_eq!([xy(&s, a).0, xy(&s, b).0, xy(&s, c).0], [0., 70., 130.]);
}

/// In a grid with mixed gaps, setting one gap moves the rest of its own row only: the other row
/// keeps its layers and gaps, so nothing there is moved over a neighbour.
#[test]
fn one_gap_of_a_grid_moves_only_its_own_row() {
    let mut s = Session::new();
    // Columns start at 100, 180 and 270; the left cells are 70 and 20 wide, the others 50.
    let mut cells = vec![];
    for (y, left) in [(0., 70.), (100., 20.)] {
        cells.push([rect(&mut s, 100., y, left, 60., None), rect(&mut s, 180., y, 50., 60., None), rect(&mut s, 270., y, 50., 60., None)]);
    }
    let ids: Vec<_> = cells.iter().flatten().copied().collect();
    let [upper, lower] = [cells[0], cells[1]];
    s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":30,"between":[lower[0],lower[1]]})).unwrap();
    assert_eq!(lower.map(|id| xy(&s, id).0), [100., 150., 240.], "the lower row's first gap is 30 and its second kept");
    assert_eq!(upper.map(|id| xy(&s, id).0), [100., 180., 270.], "the upper row stays");
}

/// A wide layer above a row of smaller ones has a gap to each of them, over each one's stretch,
/// whichever comes first in the document.
#[test]
fn a_wide_layer_has_a_gap_to_each_layer_beside_it() {
    let mut s = Session::new();
    let wide = rect(&mut s, 0., 0., 210., 60., None);
    let row: Vec<_> = [0., 80., 160.].into_iter().map(|x| rect(&mut s, x, 100., 50., 60., None)).collect();
    let ids = [&[wide], row.as_slice()].concat();
    let found: Vec<_> = gaps(s.doc().unwrap(), &ids, true).iter().map(|g| (g.before, g.after, g.cross, g.value())).collect();
    let expected: Vec<_> = row.iter().zip([0., 80., 160.]).map(|(id, x)| (wide, *id, (x, x + 50.), 40.)).collect();
    assert_eq!(found, expected);
}

/// A tall layer beside two rows is the neighbour of a layer in each: setting one of those gaps
/// alone would move it and change the other row's gap too, maybe over its layer, so it is refused.
#[test]
fn a_gap_shared_with_another_row_is_not_set_alone() {
    let mut s = Session::new();
    let upper = rect(&mut s, 100., 0., 70., 60., None);
    let lower = rect(&mut s, 100., 100., 20., 60., None);
    let tall = rect(&mut s, 180., 0., 50., 160., None);
    let ids = [upper, lower, tall];
    let found: Vec<_> = gaps(s.doc().unwrap(), &ids, false).iter().map(|g| (g.before, g.after, g.value(), g.alone)).collect();
    assert_eq!(found, [(upper, tall, 10., false), (lower, tall, 60., false)]);
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":30,"between":[lower,tall]})).is_err());
    assert_eq!(xy(&s, tall), (180., 0.));
}

/// A tall layer reaching into the next row moves with its own row's gap, but not into a layer of
/// that row hidden behind a nearer one (no gap of its own to the tall layer): that is refused, and
/// a smaller change that leaves room is not.
#[test]
fn a_gap_edit_does_not_run_a_layer_into_another_row() {
    let mut s = Session::new();
    let upper = rect(&mut s, 100., 0., 50., 60., None);
    let tall = rect(&mut s, 180., 0., 50., 160., None);
    let hidden = rect(&mut s, 100., 100., 70., 60., None);
    let nearer = rect(&mut s, 175., 100., 75., 60., None);
    let ids = [upper, tall, hidden, nearer];
    let found: Vec<_> = gaps(s.doc().unwrap(), &ids, false).iter().map(|g| (g.before, g.after, g.alone)).collect();
    assert!(found.contains(&(upper, tall, true)) && !found.iter().any(|g| (g.0, g.1) == (hidden, tall)), "{found:?}");
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":10,"between":[upper,tall]})).is_err());
    assert_eq!(xy(&s, tall), (180., 0.));
    s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":25,"between":[upper,tall]})).unwrap();
    assert_eq!(xy(&s, tall), (175., 0.));
}

/// A tall layer joins an upper layer to one in the row below: a gap of the upper row can't change
/// alone, as it would move the lower row's layer too.
#[test]
fn a_gap_edit_does_not_move_another_rows_layer() {
    let mut s = Session::new();
    let upper = rect(&mut s, 100., 0., 50., 60., None);
    let tall = rect(&mut s, 180., 0., 50., 160., None);
    let lower = rect(&mut s, 280., 100., 50., 60., None);
    let ids = [upper, tall, lower];
    let found: Vec<_> = gaps(s.doc().unwrap(), &ids, false).iter().map(|g| (g.before, g.after, g.alone)).collect();
    assert_eq!(found, [(upper, tall, false), (tall, lower, true)]);
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":40,"between":[upper,tall]})).is_err());
    assert_eq!([xy(&s, tall).0, xy(&s, lower).0], [180., 280.]);
}

/// Lower layers that reach a little into the edited row still may not be run into: a tall layer
/// moved by an upper gap is stopped before it overlaps the one it would hit below.
#[test]
fn a_gap_edit_does_not_run_into_a_layer_reaching_into_its_row() {
    let mut s = Session::new();
    let upper = rect(&mut s, 100., 0., 50., 60., None);
    let tall = rect(&mut s, 180., 0., 50., 160., None);
    let first = rect(&mut s, 0., 50., 170., 110., None);
    let second = rect(&mut s, 50., 50., 200., 110., None);
    let ids = [upper, tall, first, second];
    assert!(gaps(s.doc().unwrap(), &ids, false).iter().any(|g| (g.before, g.after, g.alone) == (upper, tall, true)));
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":10,"between":[upper,tall]})).is_err());
    assert_eq!(xy(&s, tall), (180., 0.));
}

/// A layer that follows the dragged one through a gap of the next row moves only with that row,
/// even where its bounds reach a unit into the edited row: the upper gap can't change alone.
#[test]
fn a_gap_edit_does_not_follow_a_gap_of_another_row() {
    let mut s = Session::new();
    let upper = rect(&mut s, 100., 0., 50., 60., None);
    let tall = rect(&mut s, 180., 0., 50., 160., None);
    let right = rect(&mut s, 240., 0., 110., 60., None);
    let lower = rect(&mut s, 280., 59., 50., 101., None);
    let ids = [upper, tall, right, lower];
    let found = gaps(s.doc().unwrap(), &ids, false);
    assert!(found.iter().any(|g| (g.before, g.after) == (tall, lower) && g.cross.0 >= 60.), "{found:?}");
    assert!(found.iter().any(|g| (g.before, g.after, g.alone) == (upper, tall, false)), "{found:?}");
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":40,"between":[upper,tall]})).is_err());
    assert_eq!([xy(&s, tall).0, xy(&s, lower).0], [180., 280.]);
}

/// A negative gap may move the next layer onto the one before it, but not the layers that follow
/// it: those may not be run into the layer before the gap.
#[test]
fn only_the_edited_pair_may_overlap() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 100., 60., None);
    let b = rect(&mut s, 120., 0., 20., 60., None);
    let c = rect(&mut s, 170., 0., 50., 60., None);
    let ids = [a, b, c];
    assert!(s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":-60,"between":[a,b]})).is_err());
    assert_eq!([xy(&s, b).0, xy(&s, c).0], [120., 170.]);
    s.execute("arrange.spacing", &json!({"ids":ids,"horizontal":-30,"between":[a,b]})).unwrap();
    assert!(xy(&s, b).0 < 100., "the next layer moved onto the one before the gap");
    assert!(xy(&s, c).0 >= 100., "the one after it stayed clear");
}

/// A selected layer lying over a gap (here starting before both its layers) keeps the gap's
/// handle off it: the gap's stretch across the axis is only the part that layer leaves open.
#[test]
fn a_gap_under_another_selected_layer_is_trimmed_to_its_open_part() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 60., None);
    let b = rect(&mut s, 100., 0., 50., 60., None);
    let over = rect(&mut s, -20., 10., 200., 90., None);
    let found = gaps(s.doc().unwrap(), &[a, b, over], false);
    let g = found.iter().find(|g| (g.before, g.after) == (a, b)).expect("the gap is kept where it is open");
    assert!(g.cross.0 >= 0. && g.cross.1 <= 10., "{g:?}");
    let hidden = rect(&mut s, -20., -10., 200., 110., None);
    assert!(!gaps(s.doc().unwrap(), &[a, b, hidden], false).iter().any(|g| (g.before, g.after) == (a, b)), "a covered gap has none");
}

#[test]
fn a_scrub_uses_the_original_tracks_after_crossing_and_makes_one_undo_step() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    let c = rect(&mut s, 140., 0., 50., 40., None);
    let before = s.undo_depth().0;
    s.begin_interaction("Spacing").unwrap();
    for v in [-100., 0., 30.] {
        s.execute("arrange.spacing", &json!({"ids":[a,b,c],"horizontal":v,"fromGesture":true})).unwrap();
    }
    assert_eq!(xy(&s, b), (80., 0.));
    assert_eq!(xy(&s, c), (160., 0.));
    s.commit_interaction().unwrap();
    assert_eq!(s.undo_depth().0, before + 1);
    s.undo().unwrap();
    assert_eq!(xy(&s, c), (140., 0.));
}

#[test]
fn unsafe_selections_and_invalid_axes_are_rejected_without_changes() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    for props in [json!({"locked":true}), json!({"visible":false})] {
        s.execute("node.set", &json!({"id":b,"props":props})).unwrap();
        assert!(s.execute("arrange.spacing", &json!({"ids":[a,b],"horizontal":5})).is_err());
        s.execute("node.set", &json!({"id":b,"props":{"locked":false,"visible":true}})).unwrap();
    }
    for args in [
        json!({"ids":[a,b],"vertical":5}),
        json!({"ids":[a,b],"horizontal":5,"vertical":5}),
        json!({"ids":[a,b],"horizontal":"bad"}),
        json!({"ids":[a,b],"horizontal":1e300}),
    ] {
        assert!(s.execute("arrange.spacing", &args).is_err());
        assert_eq!(xy(&s, b), (70., 0.));
    }
    let f = NodeId(
        s.execute("frame.create", &json!({"x":0,"y":0,"width":300,"height":100,"props":{"layout":"horizontal"}})).unwrap()["id"].as_u64().unwrap(),
    );
    let x = rect(&mut s, 0., 0., 50., 40., Some(f));
    let y = rect(&mut s, 70., 0., 50., 40., Some(f));
    assert!(selection_spacing(s.doc().unwrap(), &[x, y]).horizontal.is_none());
    assert!(selection_spacing(s.doc().unwrap(), &[a, x]).horizontal.is_none());
}

#[test]
fn rotated_parents_use_page_space_and_cancellation_stays_with_its_document() {
    let mut s = Session::new();
    let f = NodeId(
        s.execute("frame.create", &json!({"x":100,"y":100,"width":300,"height":200,"props":{"rotation":90}})).unwrap()["id"].as_u64().unwrap(),
    );
    let a = rect(&mut s, 0., 0., 50., 40., Some(f));
    let b = rect(&mut s, 70., 0., 50., 40., Some(f));
    let before = xy(&s, b);
    let uid = s.ds().unwrap().uid;
    s.begin_interaction("Spacing").unwrap();
    s.execute("arrange.spacing", &json!({"ids":[a,b],"vertical":40,"fromGesture":true})).unwrap();
    assert!(((xy(&s, b).1 - xy(&s, a).1).abs() - 90.0).abs() < 1e-7, "50-high rotated rectangles must have a 40-point gap");
    s.execute("file.new", &json!({})).unwrap();
    s.begin_interaction("Unrelated").unwrap();
    crate::selection_spacing::cancel_gesture(&mut s, uid);
    assert!(s.ds().unwrap().interaction.is_some());
    s.active = 0;
    assert_eq!(xy(&s, b), before);
    assert!(s.ds().unwrap().interaction.is_none());
}
