use crate::{Session, selection_reorder::ReorderLayout};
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
fn insertion_reflows_unequal_sizes_with_original_gaps_and_hierarchy() {
    for vertical in [false, true] {
        let mut s = Session::new();
        let mut ids = vec![];
        for (at, size) in [(0., 40.), (50., 60.), (120., 20.)] {
            ids.push(rect(
                &mut s,
                if vertical { 0. } else { at },
                if vertical { at } else { 0. },
                if vertical { 30. } else { size },
                if vertical { size } else { 30. },
                None,
            ));
        }
        let before = s.doc().unwrap().clone();
        // Explicit selection order must not determine visual order.
        s.execute("arrange.reorder", &json!({"ids":[ids[2],ids[0],ids[1]],"source":ids[0],"target":ids[2]})).unwrap();
        for (id, at) in [(ids[1], 0.), (ids[2], 70.), (ids[0], 100.)] {
            assert_eq!(xy(&s, id), if vertical { (0., at) } else { (at, 0.) });
            let old = before.node(id).unwrap();
            let new = s.doc().unwrap().node(id).unwrap();
            assert_eq!((new.width, new.height, new.parent), (old.width, old.height, old.parent));
        }
        assert_eq!(s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children, before.node(s.ds().unwrap().page).unwrap().children);
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap(), &before);
        s.redo().unwrap();
        assert_eq!(xy(&s, ids[0]), if vertical { (0., 100.) } else { (100., 0.) });
    }
}

#[test]
fn grids_insert_across_rows_and_swap_only_the_two_entries() {
    let mut s = Session::new();
    let mut ids = vec![];
    for row in 0..2 {
        for col in 0..3 {
            ids.push(rect(&mut s, col as f64 * 70., row as f64 * 60., 50., 40., None));
        }
    }
    let before = s.doc().unwrap().clone();
    s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":ids[4]})).unwrap();
    assert_eq!(xy(&s, ids[0]), (70., 60.));
    assert_eq!(xy(&s, ids[3]), (140., 0.));
    assert_eq!(xy(&s, ids[5]), (140., 60.));
    s.undo().unwrap();
    s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":ids[4],"swap":true})).unwrap();
    assert_eq!(xy(&s, ids[0]), (70., 60.));
    assert_eq!(xy(&s, ids[4]), (0., 0.));
    for id in [ids[1], ids[2], ids[3], ids[5]] {
        assert_eq!(s.doc().unwrap().node(id), before.node(id));
    }
}

#[test]
fn grid_reflow_keeps_gaps_with_different_sizes() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 40., 30., None);
    let b = rect(&mut s, 50., 0., 60., 30., None);
    let c = rect(&mut s, 0., 50., 40., 50., None);
    let d = rect(&mut s, 50., 50., 60., 50., None);
    s.execute("arrange.reorder", &json!({"ids":[a,b,c,d],"source":a,"target":d})).unwrap();
    assert_eq!(xy(&s, b), (0., 0.));
    assert_eq!(xy(&s, c), (70., 0.));
    assert_eq!(xy(&s, d), (0., 70.));
    assert_eq!(xy(&s, a), (70., 70.));
}

#[test]
fn previews_are_absolute_and_returning_to_start_is_a_noop() {
    let mut s = Session::new();
    let ids: Vec<_> = (0..3).map(|i| rect(&mut s, i as f64 * 70., 0., 50., 40., None)).collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    let history = s.undo_depth().0;
    s.begin_interaction("Reorder selection").unwrap();
    for target in [ids[2], ids[1], ids[0]] {
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":target,"fromGesture":true})).unwrap();
    }
    s.commit_interaction().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
    assert_eq!(s.undo_depth().0, history);
    s.begin_interaction("Reorder selection").unwrap();
    for target in [ids[1], ids[2]] {
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":target,"fromGesture":true})).unwrap();
    }
    s.commit_interaction().unwrap();
    assert_eq!(s.undo_depth().0, history + 1);
    assert_eq!(s.selection(), ids);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn invalid_selections_and_targets_do_not_edit_the_document() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    let c = rect(&mut s, 160., 0., 50., 40., None);
    for args in [
        json!({"ids":[a,b,c],"source":a,"target":b}), // Mixed gaps.
        json!({"ids":[a,b],"source":c,"target":b}),
        json!({"ids":[a,b],"source":a,"target":999999}),
        json!({"ids":[a,a,b],"source":a,"target":b}),
        json!({"ids":[a,b],"source":[],"target":b}),
    ] {
        let before = s.doc().unwrap().clone();
        assert!(s.execute("arrange.reorder", &args).is_err());
        assert_eq!(s.doc().unwrap(), &before);
    }
    for props in [json!({"locked":true}), json!({"visible":false})] {
        s.execute("node.set", &json!({"id":b,"props":props})).unwrap();
        assert!(ReorderLayout::new(s.doc().unwrap(), &[a, b]).is_none());
        s.execute("node.set", &json!({"id":b,"props":{"locked":false,"visible":true}})).unwrap();
    }
    let d = rect(&mut s, 0., 70., 50., 40., None);
    assert!(ReorderLayout::new(s.doc().unwrap(), &[a, b, c, d]).is_none(), "mixed gaps in a grid have no slots");
    let frame =
        NodeId(s.execute("frame.create", &json!({"width":300,"height":100,"props":{"layout":"horizontal"}})).unwrap()["id"].as_u64().unwrap());
    let x = rect(&mut s, 0., 0., 50., 40., Some(frame));
    let y = rect(&mut s, 70., 0., 50., 40., Some(frame));
    assert!(ReorderLayout::new(s.doc().unwrap(), &[x, y]).is_none());
    assert!(ReorderLayout::new(s.doc().unwrap(), &[a, x]).is_none());
}

#[test]
fn reordering_children_of_a_rotated_parent_uses_page_coordinates() {
    let mut s = Session::new();
    let frame = NodeId(
        s.execute("frame.create", &json!({"x":200,"y":200,"width":300,"height":100,"props":{"rotation":90}})).unwrap()["id"].as_u64().unwrap(),
    );
    let a = rect(&mut s, 0., 0., 50., 40., Some(frame));
    let b = rect(&mut s, 70., 0., 50., 40., Some(frame));
    let (pa, pb) = (xy(&s, a), xy(&s, b));
    s.execute("arrange.reorder", &json!({"ids":[a,b],"source":a,"target":b})).unwrap();
    let (qa, qb) = (xy(&s, a), xy(&s, b));
    assert!((qa.0 - pb.0).abs() < 1e-7 && (qa.1 - pb.1).abs() < 1e-7);
    assert!((qb.0 - pa.0).abs() < 1e-7 && (qb.1 - pa.1).abs() < 1e-7);
}

#[test]
fn marked_layers_move_together_along_a_row_and_a_column_with_the_gaps_kept() {
    for vertical in [false, true] {
        let mut s = Session::new();
        // Five layers 70 apart, the third one wider/taller, so the reflow has to keep gaps.
        let ids: Vec<_> = (0..5)
            .map(|i| {
                let at = i as f64 * 70. + if i > 2 { 30. } else { 0. };
                let size = if i == 2 { 80. } else { 50. };
                if vertical { rect(&mut s, 0., at, 40., size, None) } else { rect(&mut s, at, 0., size, 40., None) }
            })
            .collect();
        let along = |s: &Session, id| if vertical { xy(s, id).1 } else { xy(s, id).0 };
        let before = s.doc().unwrap().clone();
        // Mark the first two and drag the second onto the fourth slot: the block lands there.
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[1],"target":ids[3],"marked":[ids[0],ids[1]]})).unwrap();
        let order = [ids[2], ids[3], ids[0], ids[1], ids[4]];
        for pair in order.windows(2) {
            let end = |id| {
                let b = s.doc().unwrap().world_bounds(id).unwrap();
                if vertical { b.y1 } else { b.x1 }
            };
            assert!((along(&s, pair[1]) - end(pair[0]) - 20.).abs() < 1e-9, "gaps kept in the new order {order:?}");
        }
        assert_eq!(along(&s, ids[2]), 0., "the first unmarked layer closes up to the start");
        for id in &ids {
            let cross = if vertical { xy(&s, *id).0 } else { xy(&s, *id).1 };
            assert_eq!(cross, 0., "nothing leaves the row or column");
        }
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap(), &before, "one undo step");
        // Moving back towards the start, the block keeps its order and the rest make room.
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[3],"target":ids[0],"marked":[ids[4],ids[3]]})).unwrap();
        let start = |id| along(&s, id);
        assert!(start(ids[3]) < start(ids[4]) && start(ids[4]) < start(ids[0]) && start(ids[0]) < start(ids[1]));
        assert_eq!(start(ids[3]), 0.);
    }
}

#[test]
fn a_single_mark_matches_a_plain_reorder_and_swapping_stays_one_layer() {
    let mut s = Session::new();
    let ids: Vec<_> = (0..4).map(|i| rect(&mut s, i as f64 * 70., 0., 50., 40., None)).collect();
    let layout = ReorderLayout::new(s.doc().unwrap(), &ids).unwrap();
    for (source, target) in [(0, 3), (3, 1), (2, 2)] {
        assert_eq!(layout.block_positions(ids[source], &[ids[source]], ids[target], false), layout.positions(ids[source], ids[target], false));
    }
    let before = s.doc().unwrap().clone();
    for args in [
        json!({"ids":ids,"source":ids[0],"target":ids[2],"marked":[ids[0],ids[1]],"swap":true}),
        json!({"ids":ids[..3],"source":ids[0],"target":ids[2],"marked":[ids[3]]}),
        json!({"ids":ids,"source":ids[0],"target":ids[2],"marked":ids[0]}),
        json!({"ids":ids,"source":ids[0],"target":ids[2],"marked":["x"]}),
    ] {
        assert!(s.execute("arrange.reorder", &args).is_err(), "{args}");
        assert_eq!(s.doc().unwrap(), &before);
    }
}

#[test]
fn a_cancelled_block_preview_leaves_the_document_and_history_alone() {
    let mut s = Session::new();
    let ids: Vec<_> = (0..4).map(|i| rect(&mut s, 0., i as f64 * 60., 50., 40., None)).collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    let history = s.undo_depth().0;
    s.begin_interaction("Reorder selection").unwrap();
    for target in [ids[2], ids[3]] {
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":target,"marked":[ids[1]],"fromGesture":true})).unwrap();
    }
    assert_eq!(xy(&s, ids[0]), (0., 120.));
    assert_eq!(xy(&s, ids[1]), (0., 180.));
    s.cancel_interaction().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
    assert_eq!(s.undo_depth().0, history);
    // Returning the block to where it started is no edit at all.
    s.begin_interaction("Reorder selection").unwrap();
    for target in [ids[3], ids[0]] {
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":target,"marked":[ids[1]],"fromGesture":true})).unwrap();
    }
    s.commit_interaction().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
    assert_eq!(s.undo_depth().0, history);
}

#[test]
fn an_incomplete_grid_reorders_its_occupied_cells_in_reading_order() {
    let mut s = Session::new();
    // An L: two in the top row, one below the first, gaps 20 across and 30 down.
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 50., 40., None);
    let c = rect(&mut s, 0., 70., 50., 40., None);
    let layout = ReorderLayout::new(s.doc().unwrap(), &[c, b, a]).expect("an incomplete grid has slots");
    assert_eq!(layout.slots.iter().map(|(id, _)| *id).collect::<Vec<_>>(), [a, b, c], "slots in reading order");
    let before = s.doc().unwrap().clone();
    let history = s.undo_depth().0;
    s.execute("arrange.reorder", &json!({"ids":[a,b,c],"source":a,"target":c})).unwrap();
    assert_eq!([xy(&s, b), xy(&s, c), xy(&s, a)], [(0., 0.), (70., 0.), (0., 70.)], "the others close up, the empty cell stays empty");
    assert_eq!(s.undo_depth().0, history + 1);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before, "one undo step");
    s.execute("arrange.reorder", &json!({"ids":[a,b,c],"source":c,"target":a,"swap":true})).unwrap();
    assert_eq!([xy(&s, c), xy(&s, b), xy(&s, a)], [(0., 0.), (70., 0.), (0., 70.)]);
    assert_eq!(s.doc().unwrap().node(b), before.node(b), "a swap leaves the third layer alone");
}

#[test]
fn cells_of_different_sizes_keep_their_tracks_alignment_and_gaps() {
    let mut s = Session::new();
    // The first column is centred on x = 50, the second starts at 120; both rows start at their top.
    let a = rect(&mut s, 0., 0., 100., 40., None);
    let b = rect(&mut s, 120., 0., 40., 60., None);
    let c = rect(&mut s, 20., 80., 60., 40., None);
    let d = rect(&mut s, 120., 80., 40., 40., None);
    let ids = [a, b, c, d];
    let layout = ReorderLayout::new(s.doc().unwrap(), &ids).expect("an irregular grid has slots");
    for (id, at) in layout.positions(a, a, false).unwrap() {
        assert_eq!((at.x, at.y), xy(&s, id), "staying put moves nothing");
    }
    s.execute("arrange.reorder", &json!({"ids":ids,"source":a,"target":d})).unwrap();
    // New order b, c, d, a: the first column narrows to 40 and the second widens to 100, 20 apart;
    // the first row is 60 tall (b), the second starts 20 below it.
    assert_eq!([xy(&s, b), xy(&s, c), xy(&s, d), xy(&s, a)], [(0., 0.), (60., 0.), (0., 80.), (60., 80.)]);
    s.undo().unwrap();
    // A swap in a centred column centres the layer it brings in.
    s.execute("arrange.reorder", &json!({"ids":ids,"source":d,"target":c,"swap":true})).unwrap();
    assert_eq!(xy(&s, d), (30., 80.));
    assert_eq!(xy(&s, c), (120., 80.));
    assert_eq!(xy(&s, a), (0., 0.));
}

#[test]
fn an_irregular_grid_previews_live_and_commits_one_undo_step() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 80., 40., None);
    let c = rect(&mut s, 170., 0., 50., 40., None);
    let d = rect(&mut s, 70., 60., 50., 70., None);
    let ids = [a, b, c, d];
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    let history = s.undo_depth().0;
    s.begin_interaction("Reorder selection").unwrap();
    for target in [b, c, d] {
        s.execute("arrange.reorder", &json!({"ids":ids,"source":a,"target":target,"fromGesture":true})).unwrap();
    }
    // Order b, c, d, a over the cells (0,0), (0,1), (0,2), (1,1).
    assert_eq!([xy(&s, b), xy(&s, c), xy(&s, d), xy(&s, a)], [(0., 0.), (100., 0.), (170., 0.), (100., 90.)]);
    s.commit_interaction().unwrap();
    assert_eq!(s.undo_depth().0, history + 1);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn a_track_whose_layers_share_no_edge_or_centre_has_no_slots() {
    let mut s = Session::new();
    // One column: b shares a's left edge, c its right edge, so the column has no single alignment.
    let a = rect(&mut s, 0., 0., 100., 40., None);
    let b = rect(&mut s, 0., 60., 60., 40., None);
    let c = rect(&mut s, 40., 120., 60., 40., None);
    let d = rect(&mut s, 120., 0., 40., 40., None);
    assert!(ReorderLayout::new(s.doc().unwrap(), &[a, b, c, d]).is_none());
    let before = s.doc().unwrap().clone();
    assert!(s.execute("arrange.reorder", &json!({"ids":[a,b,c,d],"source":a,"target":d})).is_err());
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn a_staircase_grid_whose_columns_share_no_row_reorders_with_its_gaps_kept() {
    let mut s = Session::new();
    // Two rows 60 apart, three columns 20 apart; the first and last columns share no row.
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 0., 80., 40., None);
    let c = rect(&mut s, 70., 60., 80., 40., None);
    let d = rect(&mut s, 170., 60., 50., 40., None);
    let ids = [a, b, c, d];
    assert!(crate::selection_spacing::selection_spacing(s.doc().unwrap(), &ids).horizontal.is_none(), "the columns don't overlap");
    let layout = ReorderLayout::new(s.doc().unwrap(), &ids).expect("a staircase grid has slots");
    assert_eq!(layout.slots.iter().map(|(id, _)| *id).collect::<Vec<_>>(), ids, "slots in reading order");
    let before = s.doc().unwrap().clone();
    let history = s.undo_depth().0;
    s.execute("arrange.reorder", &json!({"ids":ids,"source":a,"target":d})).unwrap();
    // Order b, c, d, a over the same cells: the columns are 80, 80 and 50 wide, still 20 apart.
    assert_eq!([xy(&s, b), xy(&s, c), xy(&s, d), xy(&s, a)], [(0., 0.), (100., 0.), (100., 60.), (200., 60.)]);
    assert_eq!(s.undo_depth().0, history + 1);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before, "one undo step");
    s.execute("arrange.reorder", &json!({"ids":ids,"source":d,"target":a,"swap":true})).unwrap();
    assert_eq!([xy(&s, d), xy(&s, a)], [(0., 0.), (170., 60.)]);
    for id in [b, c] {
        assert_eq!(s.doc().unwrap().node(id), before.node(id), "a swap leaves the others alone");
    }
}

#[test]
fn diagonal_layers_are_no_grid() {
    let mut s = Session::new();
    let a = rect(&mut s, 0., 0., 50., 40., None);
    let b = rect(&mut s, 70., 60., 50., 40., None);
    let c = rect(&mut s, 140., 120., 50., 40., None);
    assert!(ReorderLayout::new(s.doc().unwrap(), &[a, b, c]).is_none());
    assert!(ReorderLayout::new(s.doc().unwrap(), &[a, b]).is_none());
}

#[test]
fn rows_and_columns_with_offsets_across_them_keep_their_offsets_and_gaps() {
    for vertical in [false, true] {
        let mut s = Session::new();
        // Along: 0, 70 and 140, 20 apart; across: offsets 0, 10 and 5 that share no edge or centre.
        let ids: Vec<_> = [(0., 0., 50.), (70., 10., 50.), (140., 5., 30.)]
            .into_iter()
            .map(
                |(along, across, size)| {
                    if vertical { rect(&mut s, across, along, 40., size, None) } else { rect(&mut s, along, across, size, 40., None) }
                },
            )
            .collect();
        let at = |s: &Session, id| if vertical { (xy(s, id).1, xy(s, id).0) } else { xy(s, id) };
        assert!(ReorderLayout::new(s.doc().unwrap(), &ids).is_some(), "rings show");
        let before = s.doc().unwrap().clone();
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":ids[2]})).unwrap();
        assert_eq!([at(&s, ids[1]), at(&s, ids[2]), at(&s, ids[0])], [(0., 10.), (70., 5.), (120., 0.)]);
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap(), &before, "one undo step");
        s.execute("arrange.reorder", &json!({"ids":ids,"source":ids[0],"target":ids[1],"swap":true})).unwrap();
        assert_eq!([at(&s, ids[1]), at(&s, ids[0]), at(&s, ids[2])], [(0., 10.), (70., 0.), (140., 5.)]);
    }
}

#[test]
fn deleting_marked_layers_closes_the_gaps_and_one_undo_restores_all() {
    for vertical in [false, true] {
        let mut s = Session::new();
        let mut ids = vec![];
        for at in [0., 62., 124., 186., 248.] {
            ids.push(if vertical { rect(&mut s, 0., at, 50., 50., None) } else { rect(&mut s, at, 0., 50., 50., None) });
        }
        s.execute("select.set", &json!({"ids":ids})).unwrap();
        let before = s.doc().unwrap().clone();
        let at = |s: &Session, id| if vertical { xy(s, id).1 } else { xy(s, id).0 };
        let r = s.execute("edit.delete", &json!({"ids":[ids[3],ids[1]],"closeGaps":ids})).unwrap();
        assert_eq!(r["deleted"].as_array().unwrap().len(), 2);
        let doc = s.doc().unwrap();
        assert!(!doc.contains(ids[1]) && !doc.contains(ids[3]));
        let left = [ids[0], ids[2], ids[4]];
        // In order, with the 12 px gaps of the selection.
        assert_eq!(left.map(|id| at(&s, id)), [0., 62., 124.]);
        assert_eq!(s.selection(), left);
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap(), &before);
    }
}

#[test]
fn closing_gaps_refuses_layers_outside_the_selection_or_uneven_gaps() {
    let mut s = Session::new();
    let ids: Vec<_> = [0., 62., 124.].into_iter().map(|x| rect(&mut s, x, 0., 50., 50., None)).collect();
    let other = rect(&mut s, 0., 300., 50., 50., None);
    let far = rect(&mut s, 250., 0., 50., 50., None);
    let before = s.doc().unwrap().clone();
    assert!(s.execute("edit.delete", &json!({"ids":[other],"closeGaps":ids})).is_err());
    assert!(s.execute("edit.delete", &json!({"ids":[ids[1]],"closeGaps":[ids[0],ids[1],ids[2],far]})).is_err());
    assert!(s.execute("edit.delete", &json!({"ids":[ids[1]],"closeGaps":"no"})).is_err());
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn deleting_from_a_grid_moves_the_layers_below_up_in_their_column() {
    let mut s = Session::new();
    let ids: Vec<_> = [(0., 0.), (62., 0.), (0., 62.), (62., 62.)].into_iter().map(|(x, y)| rect(&mut s, x, y, 50., 50., None)).collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    s.execute("edit.delete", &json!({"ids":[ids[0]],"closeGaps":ids})).unwrap();
    assert_eq!([xy(&s, ids[1]), xy(&s, ids[2]), xy(&s, ids[3])], [(62., 0.), (0., 0.), (62., 62.)]);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn duplicating_marked_layers_inserts_each_copy_after_its_original_and_keeps_the_gap() {
    for vertical in [false, true] {
        let mut s = Session::new();
        // Along: 0, 50 and 120, sizes 40, 60 and 20, 10 apart.
        let ids: Vec<_> = [(0., 40.), (50., 60.), (120., 20.)]
            .into_iter()
            .map(|(along, size)| if vertical { rect(&mut s, 0., along, 30., size, None) } else { rect(&mut s, along, 0., size, 30., None) })
            .collect();
        let along = |s: &Session, id| if vertical { xy(s, id).1 } else { xy(s, id).0 };
        let page = s.ds().unwrap().page;
        let before = s.doc().unwrap().clone();
        // Named twice, copied once.
        let out = s.execute("edit.duplicate", &json!({"ids":ids,"marked":[ids[1],ids[1]]})).unwrap();
        let copy = NodeId(out["ids"][0].as_u64().unwrap());
        assert_eq!(out["ids"].as_array().unwrap().len(), 1, "only the marked layer is copied");
        assert_eq!([along(&s, ids[0]), along(&s, ids[1]), along(&s, copy), along(&s, ids[2])], [0., 50., 120., 190.]);
        assert_eq!(if vertical { xy(&s, copy).0 } else { xy(&s, copy).1 }, 0., "the copy stays in line");
        let children = &s.doc().unwrap().node(page).unwrap().children;
        let pos = |id| children.iter().position(|c| *c == id).unwrap();
        assert_eq!(pos(copy), pos(ids[1]) + 1, "the copy stacks right above its original");
        assert_eq!(s.selection(), vec![copy]);
        s.undo().unwrap();
        assert_eq!(s.doc().unwrap(), &before, "one undo step");
        // Two marked layers: the second copy makes room after the first one's.
        let out = s.execute("edit.duplicate", &json!({"ids":ids,"marked":[ids[2],ids[0]]})).unwrap();
        let copies: Vec<_> = out["ids"].as_array().unwrap().iter().map(|v| NodeId(v.as_u64().unwrap())).collect();
        let mut at: Vec<_> = copies.iter().chain(&ids).map(|id| along(&s, *id)).collect();
        at.sort_by(f64::total_cmp);
        assert_eq!(at, [0., 50., 100., 170., 200.]);
        assert_eq!(along(&s, ids[2]), 170.);
    }
}

#[test]
fn repeating_an_in_line_duplicate_inserts_the_next_copy_after_the_last() {
    // Middle and last layer of a row at 0, 50 and 120, widths 40, 60 and 20, 10 apart.
    for (mark, steps) in [(1, [120., 190., 260.]), (2, [150., 180., 210.])] {
        let mut s = Session::new();
        let ids: Vec<_> = [(0., 40.), (50., 60.), (120., 20.)].into_iter().map(|(x, w)| rect(&mut s, x, 0., w, 30., None)).collect();
        let x = |s: &Session| xy(s, s.selection()[0]).0;
        // The row is the selection when `ids` is left out.
        s.execute("select.set", &json!({"ids":ids})).unwrap();
        s.execute("edit.duplicate", &json!({"marked":[ids[mark]]})).unwrap();
        assert_eq!(x(&s), steps[0]);
        for at in &steps[1..] {
            s.execute("edit.repeat", &json!({})).unwrap();
            assert_eq!(x(&s), *at, "each repeat goes after the last copy");
        }
        if mark == 1 {
            assert_eq!(xy(&s, ids[2]).0, 330., "the last layer keeps one gap after the copies");
        }
        assert_eq!(s.doc().unwrap().node(s.ds().unwrap().page).unwrap().children.len(), 6, "no copy lands on another");
        // With the copies no longer selected there is nothing to go on from: refused, unchanged.
        s.execute("select.none", &json!({})).unwrap();
        let before = s.doc().unwrap().clone();
        assert!(s.execute("edit.repeat", &json!({})).is_err());
        assert_eq!(s.doc().unwrap(), &before);
    }
}

#[test]
fn an_in_line_instance_of_a_set_takes_its_own_width_and_keeps_the_gap() {
    let mut s = Session::new();
    let variants: Vec<NodeId> = (0..2)
        .map(|k| {
            let f = rect(&mut s, 200. + f64::from(k) * 150., 0., 100., 40., None);
            NodeId(s.execute("component.create", &json!({"ids":[f]})).unwrap()["id"].as_u64().unwrap())
        })
        .collect();
    let set = NodeId(s.execute("component.combineVariants", &json!({"ids":variants})).unwrap()["id"].as_u64().unwrap());
    let b = s.doc().unwrap().world_bounds(set).unwrap();
    let left = rect(&mut s, b.x0 - 50., b.y0, 40., 30., None);
    let right = rect(&mut s, b.x1 + 10., b.y0, 40., 30., None);
    let out = s.execute("edit.duplicateAsInstances", &json!({"ids":[left,set,right],"marked":[set]})).unwrap();
    let instance = NodeId(out["ids"][0].as_u64().unwrap());
    let i = s.doc().unwrap().world_bounds(instance).unwrap();
    assert!(i.width() < b.width(), "the default variant is narrower than its set");
    assert_eq!(i.x0, b.x1 + 10., "one gap after the set");
    assert_eq!(xy(&s, right).0, i.x1 + 10., "and one gap after the instance");
}

#[test]
fn duplicating_marked_layers_refuses_what_has_no_row_or_column_place() {
    let mut s = Session::new();
    let grid: Vec<_> = (0..4).map(|i| rect(&mut s, f64::from(i % 2) * 70., f64::from(i / 2) * 60., 50., 40., None)).collect();
    let before = s.doc().unwrap().clone();
    for p in [
        json!({"ids":grid,"marked":[grid[0]]}),
        json!({"ids":grid[..2],"marked":[grid[2]]}),
        json!({"ids":grid[..2],"marked":[grid[0]],"dx":10}),
        json!({"ids":grid[..2],"marked":grid[0]}),
    ] {
        assert!(s.execute("edit.duplicate", &p).is_err(), "{p}");
        assert_eq!(s.doc().unwrap(), &before);
    }
}

#[test]
fn deleting_from_a_grid_with_unequal_rows_leaves_the_other_columns_in_place() {
    let mut s = Session::new();
    let ids: Vec<_> =
        [(0., 0., 30.), (62., 0., 30.), (0., 42., 50.), (62., 42., 50.)].into_iter().map(|(x, y, h)| rect(&mut s, x, y, 50., h, None)).collect();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    s.execute("edit.delete", &json!({"ids":[ids[0]],"closeGaps":ids})).unwrap();
    assert_eq!([xy(&s, ids[2]), xy(&s, ids[1]), xy(&s, ids[3])], [(0., 0.), (62., 0.), (62., 42.)]);
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
}

#[test]
fn deleting_the_bottom_of_a_grid_column_leaves_the_layers_above_in_place() {
    let mut s = Session::new();
    let ids: Vec<_> =
        [0., 62., 124.].into_iter().flat_map(|y| [(0., y, 30.), (62., y, 50.)]).map(|(x, y, h)| rect(&mut s, x, y, 50., h, None)).collect::<Vec<_>>();
    s.execute("select.set", &json!({"ids":ids})).unwrap();
    let before = s.doc().unwrap().clone();
    let kept: Vec<_> = ids.iter().copied().filter(|id| *id != ids[4]).collect();
    let at: Vec<_> = kept.iter().map(|id| xy(&s, *id)).collect();
    s.execute("edit.delete", &json!({"ids":[ids[4]],"closeGaps":ids})).unwrap();
    assert_eq!(kept.iter().map(|id| xy(&s, *id)).collect::<Vec<_>>(), at, "nothing was below the deleted layer");
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap(), &before);
}
