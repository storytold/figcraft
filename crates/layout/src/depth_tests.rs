//! Deeply nested layers and a resize (#210): constraints, group scaling and auto layout fill
//! follow a resize down to [`MAX_NESTING`] levels and stop there, instead of running out of stack.
//! Each case runs on a 1 MB stack, the main thread's on Windows; thousands of levels overflowed it.

use super::*;
use figcraft_doc::{AutoLayout, Constraints, Document, HConstraint, NodeKind, VConstraint};

/// Far deeper than the nesting the layout follows.
const DEEP: usize = 5000;

fn on_small_stack(f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(1 << 20).spawn(f).unwrap().join().unwrap();
}

fn width(d: &Document, id: NodeId) -> f64 {
    d.node(id).unwrap().width
}

/// A 100 × 100 frame holding `depth` frames, each inside the last and stretching with it; the
/// root and the chain from the top.
fn stretching_frames(depth: usize) -> (Document, NodeId, Vec<NodeId>) {
    let mut d = Document::new("deep");
    let page = d.first_page().unwrap();
    let root = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
    let mut chain = Vec::new();
    let mut parent = root;
    for _ in 0..depth {
        let f = d.create(parent, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
        d.get_mut(f).unwrap().constraints = Constraints { horizontal: HConstraint::LeftRight, vertical: VConstraint::TopBottom };
        chain.push(f);
        parent = f;
    }
    (d, root, chain)
}

#[test]
fn deeply_nested_frames_follow_their_constraints_without_running_out_of_stack() {
    on_small_stack(|| {
        let (mut d, root, chain) = stretching_frames(DEEP);
        set_size(&mut d, root, 200.0, 200.0);
        apply_constraints(&mut d, root, 100.0, 100.0);
        assert_eq!(width(&d, chain[0]), 200.0);
        assert_eq!(width(&d, chain[MAX_NESTING - 2]), 200.0);
        assert_eq!(width(&d, chain[DEEP - 1]), 100.0, "past the nesting the layout follows, layers stay");
    });
}

#[test]
fn a_shallow_chain_follows_all_the_way_down() {
    let (mut d, root, chain) = stretching_frames(20);
    set_size(&mut d, root, 200.0, 200.0);
    apply_constraints(&mut d, root, 100.0, 100.0);
    assert!(chain.iter().all(|f| width(&d, *f) == 200.0));
}

#[test]
fn deeply_nested_groups_scale_without_running_out_of_stack() {
    on_small_stack(|| {
        let mut d = Document::new("deep");
        let mut parent = d.first_page().unwrap();
        let root = d.create(parent, NodeKind::Group, "G", 0.0, 0.0, 100.0, 100.0).unwrap();
        parent = root;
        let mut chain = Vec::new();
        for _ in 0..DEEP {
            parent = d.create(parent, NodeKind::Group, "G", 0.0, 0.0, 100.0, 100.0).unwrap();
            chain.push(parent);
        }
        scale_group_children(&mut d, root, 2.0, 2.0);
        assert_eq!(width(&d, chain[0]), 200.0);
    });
}

#[test]
fn deeply_nested_fill_frames_lay_out_without_running_out_of_stack() {
    on_small_stack(|| {
        let mut d = Document::new("deep");
        let page = d.first_page().unwrap();
        let root = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
        d.get_mut(root).unwrap().layout = Some(AutoLayout { padding: [0.0; 4], ..AutoLayout::default() });
        let mut parent = root;
        let mut chain = Vec::new();
        for _ in 0..DEEP {
            let f = d.create(parent, NodeKind::Frame, "F", 0.0, 0.0, 10.0, 10.0).unwrap();
            let n = d.get_mut(f).unwrap();
            n.layout = Some(AutoLayout { padding: [0.0; 4], ..AutoLayout::default() });
            n.child_layout.sizing_h = Sizing::Fill;
            chain.push(f);
            parent = f;
        }
        d.get_mut(root).unwrap().width = 300.0;
        layout_frame(&mut d, root, &NoMeasure);
        assert_eq!(width(&d, chain[0]), 300.0);
        assert_eq!(width(&d, chain[DEEP - 1]), 10.0, "past the nesting the layout follows, layers stay");
    });
}

#[test]
fn snap_lines_are_bounded_across_a_frames_grids() {
    use figcraft_doc::{Document, GridKind, LayoutGrid, NodeKind};
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 4000.0, 4000.0).unwrap();
    d.get_mut(f).unwrap().grids = vec![LayoutGrid { kind: GridKind::Grid, size: 1.0, visible: true, ..LayoutGrid::default() }; 1000];
    let (xs, ys) = crate::grid_snap_lines(&d, f);
    assert!(xs.len() + ys.len() <= 200_000, "{}", xs.len() + ys.len());
    assert!(xs.len() > 4000 && ys.len() > 4000, "the first grids still give their lines");
}

#[test]
fn an_absolute_child_follows_the_last_admitted_frame_resize() {
    let (mut d, root, frames) = stretching_frames(2);
    let (child, absolute) = (frames[0], frames[1]);
    for id in [root, child] {
        d.get_mut(id).unwrap().layout = Some(AutoLayout { padding: [0.0; 4], ..Default::default() });
    }
    d.get_mut(child).unwrap().child_layout.sizing_h = Sizing::Fill;
    d.get_mut(absolute).unwrap().child_layout.absolute = true;
    set_size(&mut d, root, 200.0, 100.0);
    with_layout_budget(|| {
        WORK_LEFT.set(Some(2));
        layout_up(&mut d, root, &NoMeasure);
        assert_eq!(width(&d, child), 200.0);
        assert_eq!(width(&d, absolute), 200.0);
        set_size(&mut d, root, 400.0, 100.0);
        layout_page(&mut d, root, &NoMeasure);
        assert_eq!(width(&d, child), 200.0);
    });
    layout_page(&mut d, root, &NoMeasure);
    assert_eq!(width(&d, absolute), 400.0);
}

#[test]
fn the_allowance_is_work_so_a_frame_with_many_children_costs_more_than_an_empty_one() {
    let (mut d, root, _) = stretching_frames(0);
    d.get_mut(root).unwrap().layout = Some(AutoLayout::default());
    for _ in 0..10 {
        d.create(root, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    }
    assert!(!with_layout_budget(|| layout_frame(&mut d, root, &NoMeasure)), "the allowance covers it");
    assert!(
        with_layout_budget(|| {
            WORK_LEFT.set(Some(10));
            layout_frame(&mut d, root, &NoMeasure);
        }),
        "a frame of ten children costs eleven"
    );
    assert_eq!(WORK_LEFT.get(), None, "the allowance ends with the operation");
}

#[test]
fn a_grid_pays_for_the_cells_its_children_span() {
    let (mut d, root, _) = stretching_frames(0);
    d.get_mut(root).unwrap().layout = Some(AutoLayout { mode: LayoutMode::Grid, grid_columns: 128, ..Default::default() });
    let c = d.create(root, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(c).unwrap().child_layout.grid_column_span = 128;
    d.get_mut(c).unwrap().child_layout.grid_row_span = 50;
    let mut run = |left: usize| {
        with_layout_budget(|| {
            WORK_LEFT.set(Some(left));
            layout_frame(&mut d, root, &NoMeasure);
        })
    };
    assert!(run(50), "a span of fifty rows costs more than the frame and its child");
    assert!(!run(1_000));
}

#[test]
fn a_grid_refused_for_its_placement_work_still_moves_its_absolute_children_with_its_new_size() {
    let (mut d, root, _) = stretching_frames(0);
    d.get_mut(root).unwrap().layout = Some(AutoLayout { mode: LayoutMode::Grid, grid_columns: 128, ..Default::default() });
    d.get_mut(root).unwrap().child_layout.min_w = Some(150.0);
    let c = d.create(root, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(c).unwrap().child_layout.grid_column_span = 128;
    d.get_mut(c).unwrap().child_layout.grid_row_span = 50;
    let pinned = d.create(root, NodeKind::Rectangle, "A", 90.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(pinned).unwrap().child_layout.absolute = true;
    d.get_mut(pinned).unwrap().constraints = Constraints { horizontal: HConstraint::Right, vertical: VConstraint::Top };
    with_layout_budget(|| {
        WORK_LEFT.set(Some(50));
        layout_frame(&mut d, root, &NoMeasure);
    });
    assert_eq!(width(&d, root), 150.0);
    assert_eq!(d.node(pinned).unwrap().transform.translation().x, 140.0, "it keeps its distance from the right edge");
}
