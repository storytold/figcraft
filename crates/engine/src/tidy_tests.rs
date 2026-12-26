//! Tidy up (`arrange.tidy`) against what was measured in Figma's web app on 2026-11-12: a row, a
//! column and a 2 x 3 grid of unequal sizes, eight runs on the gap, and the cases where the menu
//! row is greyed out. Figma keeps the order and sizes, evens one gap per axis and keeps the first
//! layer where it is. Tests whose message says "not measured in Figma" pin FigCraft's own choice.

use crate::Session;
use figcraft_doc::NodeId;
use serde_json::json;

fn make(s: &mut Session, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    NodeId(s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": w, "height": h})).unwrap()["id"].as_u64().unwrap())
}
fn xy(s: &Session, id: NodeId) -> (f64, f64) {
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.x0, b.y0)
}
fn size(s: &Session, id: NodeId) -> (f64, f64) {
    let n = s.doc().unwrap().node(id).unwrap();
    (n.width, n.height)
}
fn tidy(s: &mut Session, ids: &[NodeId]) {
    s.execute("arrange.tidy", &json!({"ids": ids})).unwrap();
}
fn can(s: &Session, ids: &[NodeId]) -> bool {
    crate::tidy::can_tidy(s.doc().unwrap(), ids)
}
fn all_xy(s: &Session, ids: &[NodeId]) -> Vec<(f64, f64)> {
    ids.iter().map(|i| xy(s, *i)).collect()
}
/// Squares of 50 at Y 0 with the given X values.
fn squares(s: &mut Session, xs: &[f64]) -> Vec<NodeId> {
    xs.iter().map(|x| make(s, *x, 0.0, 50.0, 50.0)).collect()
}
fn xs_of(s: &Session, ids: &[NodeId]) -> Vec<f64> {
    ids.iter().map(|i| xy(s, *i).0).collect()
}

fn row(s: &mut Session, xs: [f64; 4]) -> Vec<NodeId> {
    vec![make(s, xs[0], 0., 50., 30.), make(s, xs[1], 10., 70., 50.), make(s, xs[2], -5., 40., 40.), make(s, xs[3], 8., 60., 20.)]
}
fn grid(s: &mut Session) -> Vec<NodeId> {
    vec![
        make(s, 0., 0., 50., 30.),
        make(s, 80., 5., 70., 50.),
        make(s, 190., -3., 40., 40.),
        make(s, 2., 90., 60., 20.),
        make(s, 85., 95., 40., 50.),
        make(s, 200., 92., 55., 35.),
    ]
}

#[test]
fn a_row_keeps_its_order_sizes_and_y_and_evens_the_gaps() {
    let mut s = Session::new();
    let ids = row(&mut s, [0., 80., 190., 260.]);
    let before = s.undo_depth();
    tidy(&mut s, &ids);
    assert_eq!(all_xy(&s, &ids), vec![(0., 0.), (80., 10.), (180., -5.), (250., 8.)]);
    assert_eq!(size(&s, ids[1]), (70., 50.));
    assert_eq!(size(&s, ids[3]), (60., 20.));
    assert_eq!(s.undo_depth().0, before.0 + 1);
    s.undo().unwrap();
    assert_eq!(xy(&s, ids[3]), (260., 8.));
}

#[test]
fn gaps_that_all_differ_take_their_mean_taken_down() {
    let mut s = Session::new();
    let ids = row(&mut s, [0., 130., 220., 305.]);
    tidy(&mut s, &ids);
    assert_eq!(all_xy(&s, &ids), vec![(0., 0.), (98., 10.), (216., -5.), (304., 8.)]);
    // Gaps 30, 40, 21 (the third layer 49 wide, 50 tall).
    let mut s = Session::new();
    let ids =
        vec![make(&mut s, 0., 0., 50., 30.), make(&mut s, 80., 10., 70., 50.), make(&mut s, 190., -5., 49., 50.), make(&mut s, 260., 8., 60., 20.)];
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 80., 180., 259.]);
}

#[test]
fn a_column_keeps_x_and_evens_the_vertical_gaps() {
    let mut s = Session::new();
    let ids =
        vec![make(&mut s, 0., 0., 50., 30.), make(&mut s, 8., 60., 70., 50.), make(&mut s, -5., 150., 40., 40.), make(&mut s, 6., 220., 60., 20.)];
    tidy(&mut s, &ids);
    assert_eq!(all_xy(&s, &ids), vec![(0., 0.), (8., 60.), (-5., 140.), (6., 210.)]);
}

#[test]
fn the_gap_is_the_most_common_one_else_the_mean() {
    // (X before, widths, X after): cases 1, 2, 3, 4, 5, 7 and 8 of the second run.
    let cases: [(&[f64], &[f64], &[f64]); 7] = [
        (&[0., 60., 160.], &[50., 50., 50.], &[0., 80., 160.]),
        (&[0., 100., 160.], &[50., 50., 50.], &[0., 80., 160.]),
        (&[0., 70., 140.], &[50., 50., 50.], &[0., 70., 140.]),
        (&[0., 50., 160.], &[50., 50., 50.], &[0., 80., 160.]),
        (&[0., 60., 120., 240.], &[50., 50., 50., 50.], &[0., 60., 120., 180.]),
        (&[0., 70., 210.], &[50., 100., 30.], &[0., 80., 210.]),
        (&[0., 60., 120., 220., 360.], &[50., 50., 50., 50., 50.], &[0., 60., 120., 180., 240.]),
    ];
    for (n, (before, widths, after)) in cases.iter().enumerate() {
        let mut s = Session::new();
        let ids: Vec<NodeId> = before.iter().zip(widths.iter()).map(|(x, w)| make(&mut s, *x, 0., *w, 50.)).collect();
        tidy(&mut s, &ids);
        assert_eq!(xs_of(&s, &ids), after.to_vec(), "case {n}");
        assert!(xy(&s, ids[0]).1 == 0.0 && xy(&s, ids[1]).1 == 0.0, "case {n}: Y kept");
    }
}

/// Within a pixel: Figma read 52 for the vertical gap in one column and 51 in two (the mean of 60,
/// 40, 55 is 51.67), probably from pixel snapping, so a layer's place along a stack may differ by one.
fn near(got: &[(f64, f64)], want: &[(f64, f64)]) {
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        assert!((g.0 - w.0).abs() <= 1.0 && (g.1 - w.1).abs() <= 1.0, "{got:?} vs {want:?}");
    }
}

#[test]
fn a_grid_is_tidied_by_columns() {
    let mut s = Session::new();
    let ids = grid(&mut s);
    tidy(&mut s, &ids);
    near(&all_xy(&s, &ids), &[(6., -3.), (93., -3.), (203., -3.), (1., 79.), (108., 98.), (195., 88.)]);
    assert_eq!(size(&s, ids[4]), (40., 50.));
}

#[test]
fn a_transposed_grid_is_tidied_by_rows() {
    let mut s = Session::new();
    let ids = vec![
        make(&mut s, 0., 0., 30., 50.),
        make(&mut s, 5., 80., 50., 70.),
        make(&mut s, -3., 190., 40., 40.),
        make(&mut s, 90., 2., 20., 60.),
        make(&mut s, 95., 85., 50., 40.),
        make(&mut s, 92., 200., 35., 55.),
    ];
    tidy(&mut s, &ids);
    near(&all_xy(&s, &ids), &[(-3., 6.), (-3., 93.), (-3., 203.), (78., 1.), (98., 108.), (88., 195.)]);
}

#[test]
fn two_layers_and_a_selection_in_one_cell_are_left_alone() {
    let mut s = Session::new();
    let two = squares(&mut s, &[0., 87.]);
    let before = (all_xy(&s, &two), s.undo_depth());
    tidy(&mut s, &two);
    assert_eq!((all_xy(&s, &two), s.undo_depth()), before, "two layers");
    assert!(!can(&s, &two));

    let mut s = Session::new();
    let tri = vec![make(&mut s, 100., 460., 50., 30.), make(&mut s, 140., 430., 80., 60.), make(&mut s, 130., 400., 30., 90.)];
    let before = (all_xy(&s, &tri), s.undo_depth());
    tidy(&mut s, &tri);
    assert_eq!((all_xy(&s, &tri), s.undo_depth()), before, "overlapping triple");
    assert!(!can(&s, &tri));
}

#[test]
fn a_tidy_that_moves_nothing_adds_no_undo_step() {
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 70., 140.]);
    let before = s.undo_depth();
    tidy(&mut s, &ids);
    assert_eq!(s.undo_depth(), before);
    assert_eq!(xs_of(&s, &ids), vec![0., 70., 140.]);
    assert!(can(&s, &ids));
}

#[test]
fn two_equally_common_gaps_give_the_smaller() {
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 60., 120., 220., 320.]);
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 60., 120., 180., 240.]);
}

#[test]
fn a_mean_is_rounded_half_up() {
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 60., 135.]);
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 68., 136.], "a mean of 17.5 goes up");
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 60., 135., 215.]);
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 72., 144., 216.], "a mean of 21.67 goes to 22");
}

#[test]
fn layers_on_a_diagonal_are_unavailable() {
    let mut s = Session::new();
    let ids = vec![make(&mut s, 0., 0., 50., 50.), make(&mut s, 60., 70., 50., 50.), make(&mut s, 140., 150., 50., 50.)];
    let before = (all_xy(&s, &ids), s.undo_depth());
    tidy(&mut s, &ids);
    assert_eq!((all_xy(&s, &ids), s.undo_depth()), before);
    assert!(!can(&s, &ids));
}

#[test]
fn a_grid_with_an_empty_place_is_unavailable() {
    let mut s = Session::new();
    let ids = vec![
        make(&mut s, 0., 0., 50., 50.),
        make(&mut s, 70., 0., 50., 50.),
        make(&mut s, 150., 0., 50., 50.),
        make(&mut s, 0., 80., 50., 50.),
        make(&mut s, 72., 90., 50., 50.),
    ];
    let before = (all_xy(&s, &ids), s.undo_depth());
    tidy(&mut s, &ids);
    assert_eq!((all_xy(&s, &ids), s.undo_depth()), before, "not measured in Figma: an empty place in a grid");
    assert!(!can(&s, &ids), "not measured in Figma: an empty place in a grid");
}

#[test]
fn an_overlapping_pair_in_a_row_is_tidied_and_its_negative_gap_counts() {
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 60., 105., 170.]);
    assert!(can(&s, &ids));
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 57., 114., 171.], "gaps 10, -5, 15 have the mean 6.67, which gives 7");
}

#[test]
fn layers_in_an_auto_layout_flow_are_left_alone() {
    let mut s = Session::new();
    let f = NodeId(
        s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 100, "props": {"layout": "horizontal"}})).unwrap()["id"]
            .as_u64()
            .unwrap(),
    );
    let ids: Vec<NodeId> = (0..3)
        .map(|_| NodeId(s.execute("shape.rectangle", &json!({"width": 50, "height": 50, "parent": f})).unwrap()["id"].as_u64().unwrap()))
        .collect();
    let before = (all_xy(&s, &ids), s.undo_depth());
    tidy(&mut s, &ids);
    assert_eq!((all_xy(&s, &ids), s.undo_depth()), before, "not measured in Figma: auto layout flow children");
    assert!(!can(&s, &ids), "not measured in Figma: auto layout flow children");
    for id in &ids {
        s.execute("node.set", &json!({"id": id, "props": {"absolute": true}})).unwrap();
    }
    for (id, x) in ids.iter().zip([0., 60., 160.]) {
        s.execute("node.set", &json!({"id": id, "props": {"x": x, "y": 0}})).unwrap();
    }
    assert_eq!(xs_of(&s, &ids), vec![0., 60., 160.]);
    assert!(can(&s, &ids));
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 80., 160.]);
}

#[test]
fn an_irregular_selection_is_unavailable() {
    let mut s = Session::new();
    let ids = vec![make(&mut s, 0., 0., 200., 30.), make(&mut s, 0., 50., 90., 50.), make(&mut s, 110., 50., 90., 50.)];
    let before = (all_xy(&s, &ids), s.undo_depth());
    tidy(&mut s, &ids);
    assert_eq!((all_xy(&s, &ids), s.undo_depth()), before);
    assert!(!can(&s, &ids));
}

#[test]
fn spacing_sets_the_gap_and_takes_two_layers() {
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 60., 160.]);
    s.execute("arrange.tidy", &json!({"ids": ids, "spacing": 12})).unwrap();
    assert_eq!(xs_of(&s, &ids), vec![0., 62., 124.]);
    let mut s = Session::new();
    let two = squares(&mut s, &[0., 87.]);
    s.execute("arrange.tidy", &json!({"ids": two, "spacing": 12})).unwrap();
    assert_eq!(xs_of(&s, &two), vec![0., 62.]);
    assert!(!can(&s, &two));
}

#[test]
fn without_pixel_snapping_a_centred_layer_keeps_its_half_pixel() {
    let mut s = Session::new();
    s.execute("view.snapPixel", &json!({"on": false})).unwrap();
    let ids = grid(&mut s);
    tidy(&mut s, &ids);
    let got = all_xy(&s, &ids);
    assert_eq!(got.get(2).map(|p| p.0), Some(202.5), "not measured in Figma: no rounding with Snap to pixel grid off");
    near(&got, &[(6., -3.), (93., -3.), (202.5, -3.), (1., 79.), (108., 98.), (195., 88.)]);
}

#[test]
fn with_a_larger_pixel_grid_a_tidied_grid_lands_on_its_cells() {
    let mut s = Session::new();
    s.execute("view.pixelGridSize", &json!({"size": 8})).unwrap();
    let ids = grid(&mut s);
    tidy(&mut s, &ids);
    let got = all_xy(&s, &ids);
    assert_eq!(got.len(), ids.len());
    // The grid packs as columns: x is the axis that is rounded.
    assert!(got.iter().all(|p| (p.0 / 8.0 - (p.0 / 8.0).round()).abs() < 1e-6), "positions across the columns sit on the grid of 8: {got:?}");
}

#[test]
fn a_grid_cell_larger_than_the_layers_keeps_the_columns_apart() {
    let mut s = Session::new();
    s.execute("view.pixelGridSize", &json!({"size": 100})).unwrap();
    // A 2 x 2 grid of 20 px squares with columns at 0 and 30: rounding both to the grid of 100
    // alone would stack the second column on the first.
    let ids =
        vec![make(&mut s, 0., 0., 20., 20.), make(&mut s, 30., 0., 20., 20.), make(&mut s, 0., 30., 20., 20.), make(&mut s, 30., 30., 20., 20.)];
    tidy(&mut s, &ids);
    let got = all_xy(&s, &ids);
    assert_eq!(got.len(), 4);
    let on_grid = |x: f64| (x / 100.0 - (x / 100.0).round()).abs() < 1e-6;
    assert!(got.iter().all(|p| on_grid(p.0)), "columns sit on the grid of 100: {got:?}");
    for (left, right) in [(0, 1), (2, 3)] {
        assert!(got[right].0 >= got[left].0 + 20.0, "the second column stays after the first without overlapping: {got:?}");
    }
}

#[test]
fn a_rotated_layer_is_tidied_by_its_box() {
    let mut s = Session::new();
    let a = make(&mut s, 0., 0., 50., 50.);
    let m = make(&mut s, 80., 0., 40., 40.);
    let c = make(&mut s, 200., 0., 50., 50.);
    s.execute("node.set", &json!({"id": m, "props": {"rotation": 30}})).unwrap();
    let boxes = |s: &Session| -> Vec<figcraft_geom::Rect> { [a, m, c].iter().map(|i| s.doc().unwrap().world_bounds(*i).unwrap()).collect() };
    let b = boxes(&s);
    let (g1, g2) = (b[1].x0 - b[0].x1, b[2].x0 - b[1].x1);
    let want = ((g1 + g2) / 2.0 + 0.5).floor();
    let rot = figcraft_geom::rotation_degrees(s.doc().unwrap().node(m).unwrap().transform);
    tidy(&mut s, &[a, m, c]);
    let b = boxes(&s);
    assert_eq!(b[0].x0, 0.0);
    assert!(((b[1].x0 - b[0].x1) - want).abs() < 1e-6);
    assert!(((b[2].x0 - b[1].x1) - want).abs() < 1e-6);
    let after = figcraft_geom::rotation_degrees(s.doc().unwrap().node(m).unwrap().transform);
    assert!((rot - after).abs() < 1e-9, "rotation unchanged");
}

/// Rectangles at Y 0, H 50 with the given (X, W) pairs.
fn bars(s: &mut Session, xw: &[(f64, f64)]) -> Vec<NodeId> {
    xw.iter().map(|(x, w)| make(s, *x, 0.0, *w, 50.0)).collect()
}

#[test]
fn a_row_whose_layers_overlap_in_a_chain_is_tidied_at_its_most_common_gap() {
    // Measured in Figma's web app on 2026-11-13: gaps -10, -10, 20 give X 0, 40, 80, 120.
    let mut s = Session::new();
    let ids = squares(&mut s, &[0., 40., 80., 150.]);
    assert!(can(&s, &ids), "the first and third layers don't overlap, the chain still counts as a row");
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 40., 80., 120.]);
}

#[test]
fn a_negative_gap_is_raised_so_no_layer_reaches_the_one_two_before() {
    // Measured in Figma's web app on 2026-11-13, X before 0, 80, 200, 260, 400, 460.
    let cases: [([f64; 6], [f64; 6]); 4] = [
        ([100., 10., 100., 100., 100., 100.], [0., 96., 102., 198., 294., 390.]),
        ([100., 20., 100., 100., 100., 100.], [0., 91., 102., 193., 284., 375.]),
        ([100., 30., 100., 100., 100., 100.], [0., 86., 102., 188., 274., 360.]),
        ([100., 100., 100., 10., 100., 100.], [0., 96., 192., 288., 294., 390.]),
    ];
    for (widths, want) in cases {
        let mut s = Session::new();
        let xs = [0., 80., 200., 260., 400., 460.];
        let pairs: Vec<(f64, f64)> = xs.iter().copied().zip(widths).collect();
        let ids = bars(&mut s, &pairs);
        tidy(&mut s, &ids);
        assert_eq!(xs_of(&s, &ids), want.to_vec(), "widths {widths:?}");
    }
}

#[test]
fn a_narrow_first_layer_still_keeps_the_second_after_it() {
    // Not measured in Figma (it kept the order in every run): the modal gap -40 would start the
    // second layer at -30, before a 10 wide first layer, so the gap is raised to -9.
    let mut s = Session::new();
    let xs = [0., 80., 200., 260., 400., 460.];
    let widths = [10., 100., 100., 100., 100., 100.];
    let pairs: Vec<(f64, f64)> = xs.iter().copied().zip(widths).collect();
    let ids = bars(&mut s, &pairs);
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 1., 92., 183., 274., 365.]);
}

#[test]
fn a_negative_gap_between_equal_widths_is_the_most_common_gap() {
    let mut s = Session::new();
    let xs = [0., 80., 200., 260., 400., 460.];
    let pairs: Vec<(f64, f64)> = xs.iter().map(|x| (*x, 100.)).collect();
    let ids = bars(&mut s, &pairs);
    tidy(&mut s, &ids);
    assert_eq!(xs_of(&s, &ids), vec![0., 60., 120., 180., 240., 300.]);
}

#[test]
fn an_explicit_spacing_is_not_raised() {
    // Not measured in Figma: the Spacing field stays as typed.
    let mut s = Session::new();
    let pairs: Vec<(f64, f64)> = [(0., 100.), (80., 10.), (200., 100.)].to_vec();
    let ids = bars(&mut s, &pairs);
    s.execute("arrange.tidy", &json!({"ids": ids, "spacing": -40})).unwrap();
    assert_eq!(xs_of(&s, &ids), vec![0., 60., 30.]);
}
