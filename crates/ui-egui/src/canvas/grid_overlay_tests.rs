//! Layout grids show on every frame that has them, not only on the page's top-level frames
//! (#3221): a frame nested in another frame or in a group draws its grids, a hidden container or
//! grid hides them, and a frame that clips its content cuts its nested frames' grids to its
//! outline, rounded corners included.

use std::sync::Arc;

use egui::{Color32, Context, LayerId, Pos2, Rect, Shape, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_engine::tools::{PointerEvent, PointerKind};
use serde_json::{Value, json};

use super::overlays::{grid_frames, grid_layers, outlined_layers, overlays};
use super::selection_cache_tests::drawn;
use crate::theme::{Tokens, set_canvas_page};
use crate::{FigApp, NoServices};

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn frame(s: &mut Session, parent: Option<NodeId>) -> NodeId {
    frame_at(s, parent, 20, 20)
}

fn frame_at(s: &mut Session, parent: Option<NodeId>, x: i32, y: i32) -> NodeId {
    let mut p = json!({"type": "frame", "x": x, "y": y, "width": 100, "height": 100});
    if let Some(parent) = parent {
        p["parent"] = json!(parent.0);
    }
    id(s.execute("node.create", &p).unwrap())
}

fn doc(app: &FigApp) -> figcraft_doc::Document {
    app.session.doc().unwrap().clone()
}

fn app(s: Session) -> (FigApp, Context) {
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.canvas.rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    (app, ctx)
}

#[test]
fn a_nested_frame_draws_its_layout_grids() {
    let mut s = Session::new();
    let outer = frame(&mut s, None);
    let inner = frame(&mut s, Some(outer));
    let deeper = frame(&mut s, Some(inner));
    let (mut app, ctx) = app(s);
    let mut before = drawn(&app, &ctx);
    for (f, kind) in [(inner, "grid"), (deeper, "columns"), (deeper, "rows")] {
        app.session.execute("grid.add", &json!({"ids": [f], "grid": {"kind": kind}})).unwrap();
        let after = drawn(&app, &ctx);
        assert!(after > before, "a {kind} layout grid on a nested frame draws");
        before = after;
    }
    app.session.execute("view.layoutGrids", &json!({})).unwrap();
    assert!(drawn(&app, &ctx) < before, "hiding layout grids hides the nested ones");
}

#[test]
fn hiding_one_grid_leaves_the_others_showing() {
    let mut s = Session::new();
    let outer = frame(&mut s, None);
    let inner = frame(&mut s, Some(outer));
    let (mut app, ctx) = app(s);
    let none = drawn(&app, &ctx);
    for kind in ["columns", "rows"] {
        app.session.execute("grid.add", &json!({"ids": [inner], "grid": {"kind": kind}})).unwrap();
    }
    let both = drawn(&app, &ctx);
    let mut grids = app.session.doc().unwrap().node(inner).unwrap().grids.clone();
    grids[0].visible = false;
    app.session.execute("node.set", &json!({"id": inner, "props": {"grids": grids}})).unwrap();
    let one = drawn(&app, &ctx);
    assert!(one < both, "the hidden grid goes");
    assert!(one > none, "the other stays");
}

#[test]
fn a_frame_in_a_group_draws_its_grids_and_a_hidden_container_hides_them() {
    let mut s = Session::new();
    let outer = frame(&mut s, None);
    let inner = frame(&mut s, Some(outer));
    let loose = frame(&mut s, None);
    let group = id(s.execute("object.group", &json!({"ids": [loose]})).unwrap());
    let (mut app, ctx) = app(s);
    let plain = drawn(&app, &ctx);
    app.session.execute("grid.add", &json!({"ids": [loose]})).unwrap();
    let grouped = drawn(&app, &ctx);
    assert!(grouped > plain, "a frame in a group draws its grids");
    app.session.execute("grid.add", &json!({"ids": [inner]})).unwrap();
    let both = drawn(&app, &ctx);
    assert!(both > grouped);
    app.session.execute("node.set", &json!({"id": outer, "props": {"visible": false}})).unwrap();
    assert!(drawn(&app, &ctx) < both, "a hidden parent hides its frame's grids");
    app.session.execute("node.set", &json!({"id": group, "props": {"visible": false}})).unwrap();
    assert!(drawn(&app, &ctx) < grouped, "a hidden group hides its frame's grids");
}

/// The points of every line and filled shape one frame of the canvas overlays draws, a list per
/// shape (screen points).
fn drawn_points(app: &FigApp, ctx: &Context) -> Vec<Vec<Pos2>> {
    let mut out = ctx.run_ui(Default::default(), |ui| {
        overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
    });
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::LineSegment { points, .. } => Some(points.to_vec()),
            Shape::Path(p) => Some(p.points.clone()),
            Shape::Rect(r) => Some(vec![r.rect.left_top(), r.rect.right_top(), r.rect.right_bottom(), r.rect.left_bottom()]),
            // What a mesh fills (its smoothing fades out past that).
            Shape::Mesh(m) => Some(m.vertices.iter().filter(|v| v.color.a() > 0).map(|v| v.pos).collect()),
            _ => None,
        })
        .collect()
}

/// The shapes `after` draws that `before` didn't.
fn added(before: &[Vec<Pos2>], after: Vec<Vec<Pos2>>) -> Vec<Vec<Pos2>> {
    after.into_iter().filter(|s| !before.contains(s)).collect()
}

/// How many shapes the canvas overlays draw inside `r` (screen points).
fn drawn_within(app: &FigApp, ctx: &Context, r: Rect) -> usize {
    drawn_points(app, ctx).iter().filter(|s| s.iter().all(|p| r.expand(0.5).contains(*p))).count()
}

#[test]
fn a_clipping_frame_cuts_its_nested_frames_grids_to_its_box() {
    let mut s = Session::new();
    let outer = frame_at(&mut s, None, 0, 0);
    // Half out of the outer frame, and wholly out of it.
    let partly = frame_at(&mut s, Some(outer), 50, 50);
    let outside = frame_at(&mut s, Some(outer), 300, 0);
    let (mut app, ctx) = app(s);
    assert!(app.session.doc().unwrap().node(outer).unwrap().clip, "a new frame clips its content");
    let b = doc(&app).world_bounds(outer).unwrap();
    let outer_on_screen = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
    let (before, within_before) = (drawn(&app, &ctx), drawn_within(&app, &ctx, outer_on_screen));

    app.session.execute("grid.add", &json!({"ids": [outside]})).unwrap();
    assert_eq!(drawn(&app, &ctx), before, "a frame clipped away entirely draws no grids");

    app.session.execute("grid.add", &json!({"ids": [partly]})).unwrap();
    let all = drawn(&app, &ctx);
    assert!(all > before, "a partly clipped frame draws its grids");
    assert_eq!(all - before, drawn_within(&app, &ctx, outer_on_screen) - within_before, "cut to the clipping frame's box");

    // The outer frame no longer clips: the nested grids are not cut, and the one outside shows.
    app.session.execute("node.set", &json!({"id": outer, "props": {"clip": false}})).unwrap();
    assert!(drawn(&app, &ctx) > all, "the frame outside draws its grids too");
    assert_eq!(drawn_within(&app, &ctx, outer_on_screen), within_before, "nothing is cut to the outer frame");
}

#[test]
fn a_clipping_frames_rounded_corners_cut_its_nested_frames_grids() {
    for kind in ["grid", "columns", "rows"] {
        let mut s = Session::new();
        // A circle: a 100 × 100 frame rounded by half its side.
        let outer = frame_at(&mut s, None, 0, 0);
        s.execute("node.set", &json!({"id": outer, "props": {"cornerRadius": 50}})).unwrap();
        // In its top-left corner, mostly outside the circle.
        let corner = id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 40, "height": 40, "parent": outer})).unwrap());
        let (mut app, ctx) = app(s);
        let before = drawn_points(&app, &ctx);
        // Two bands 15 wide (the default five with their gutters leave a 40-wide frame none).
        let grid = json!({"kind": kind, "count": 2, "gutter": 10, "offset": 0});
        app.session.execute("grid.add", &json!({"ids": [corner], "grid": grid})).unwrap();
        let grid = added(&before, drawn_points(&app, &ctx));
        assert!(!grid.is_empty(), "{kind}: the part inside the circle shows");
        let (centre, edge) = (app.to_screen(50.0, 50.0), app.to_screen(100.0, 50.0));
        let radius = (edge - centre).length();
        for p in grid.iter().flatten() {
            assert!((*p - centre).length() <= radius + 0.5, "{kind}: {p:?} is outside the rounded corner");
        }
        // Square corners leave the frame's own corner showing.
        app.session.execute("node.set", &json!({"id": outer, "props": {"cornerRadius": 0}})).unwrap();
        let square = added(&before, drawn_points(&app, &ctx));
        assert!(square.iter().flatten().any(|p| (*p - centre).length() > radius + 1.0), "{kind}: the square corner shows the grid");
    }
}

#[test]
fn a_band_cut_by_rounded_corners_fills_evenly_and_fades_only_at_its_edge() {
    for kind in ["columns", "rows"] {
        let mut s = Session::new();
        // A circle, filled by one band of a frame as large.
        let outer = frame_at(&mut s, None, 0, 0);
        s.execute("node.set", &json!({"id": outer, "props": {"cornerRadius": 50}})).unwrap();
        let inner = frame_at(&mut s, Some(outer), 0, 0);
        let (mut app, ctx) = app(s);
        let shapes = |app: &FigApp| {
            let mut out = ctx.run_ui(Default::default(), |ui| {
                overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
            });
            out.textures_delta.clear();
            out.shapes
        };
        let before: Vec<Shape> = shapes(&app).into_iter().map(|s| s.shape).collect();
        let band = json!({"kind": kind, "count": 1, "gutter": 0, "offset": 0});
        app.session.execute("grid.add", &json!({"ids": [inner], "grid": band})).unwrap();
        let new: Vec<_> = shapes(&app).into_iter().filter(|s| !before.contains(&s.shape)).collect();
        // The triangles as the screen gets them, edge smoothing included.
        let vertices: Vec<egui::epaint::Vertex> = ctx
            .tessellate(new, 1.0)
            .into_iter()
            .flat_map(|p| match p.primitive {
                egui::epaint::Primitive::Mesh(m) => m.vertices,
                _ => Vec::new(),
            })
            .collect();
        let full = vertices.iter().map(|v| v.color.a()).max().unwrap_or(0);
        assert!(full > 0, "{kind}: the band fills");
        let (centre, edge) = (app.to_screen(50.0, 50.0), app.to_screen(100.0, 50.0));
        let radius = (edge - centre).length();
        for v in vertices.iter().filter(|v| v.color.a() < full) {
            let off = ((v.pos - centre).length() - radius).abs();
            assert!(off <= 1.5, "{kind}: a fade at {:?}, {off} points from the outline, would show a seam", v.pos);
        }
    }
}

#[test]
fn rows_meeting_where_a_rounded_outline_bends_fade_only_outside_themselves() {
    let mut s = Session::new();
    // A circle; two equal rows without a gutter meet across its middle, where its outline has a
    // vertex and so its strips divide.
    let outer = frame_at(&mut s, None, 0, 0);
    s.execute("node.set", &json!({"id": outer, "props": {"cornerRadius": 50}})).unwrap();
    let inner = frame_at(&mut s, Some(outer), 0, 0);
    let (mut app, ctx) = app(s);
    let shapes = |app: &FigApp| {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
        });
        out.textures_delta.clear();
        out.shapes
    };
    let before: Vec<Shape> = shapes(&app).into_iter().map(|s| s.shape).collect();
    let rows = json!({"kind": "rows", "count": 2, "gutter": 0, "offset": 0});
    app.session.execute("grid.add", &json!({"ids": [inner], "grid": rows})).unwrap();
    let new: Vec<_> = shapes(&app).into_iter().filter(|s| !before.contains(&s.shape)).collect();
    assert_eq!(new.len(), 2, "a mesh per row");
    let (centre, edge) = (app.to_screen(50.0, 50.0), app.to_screen(100.0, 50.0));
    let radius = (edge - centre).length();
    for row in new {
        // Each row as the screen gets it, edge smoothing included.
        let vertices: Vec<egui::epaint::Vertex> = ctx
            .tessellate(vec![row], 1.0)
            .into_iter()
            .flat_map(|p| match p.primitive {
                egui::epaint::Primitive::Mesh(m) => m.vertices,
                _ => Vec::new(),
            })
            .collect();
        let filled: Vec<Pos2> = vertices.iter().filter(|v| v.color.a() > 0).map(|v| v.pos).collect();
        let (y0, y1) = filled.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), p| (a.min(p.y), b.max(p.y)));
        assert!(y1 - y0 > 10.0, "the row fills");
        // A fade's clear edge lies outside the row: past the circle or past the row's top or bottom.
        for v in vertices.iter().filter(|v| v.color.a() == 0) {
            let in_circle = (v.pos - centre).length() < radius - 0.5;
            let in_rows_span = v.pos.y > y0 + 0.5 && v.pos.y < y1 - 0.5;
            assert!(!(in_circle && in_rows_span), "a fade into the row's own fill at {:?} ({y0}–{y1})", v.pos);
        }
    }
}

#[test]
fn rows_cut_by_a_circle_split_into_parts_that_each_fill_and_together_cover_it() {
    use super::grid_clip::{ClipArea, area};
    use figcraft_geom::Point;
    let circle = figcraft_geom::rounded_rect(100.0, 100.0, [50.0; 4], 0.0);
    let clip = ClipArea::of(&circle, 0.25);
    let mut total = 0.0;
    // Two equal rows meeting across the middle, where the outline has a vertex.
    for (y0, y1) in [(0.0, 50.0), (50.0, 100.0)] {
        let band = [Point::new(0.0, y0), Point::new(100.0, y0), Point::new(100.0, y1), Point::new(0.0, y1)];
        for p in clip.polygon(&band) {
            let a = area(&p);
            assert!(a > 1e-6, "rows {y0}–{y1}: a part with no area, {p:?}");
            assert!(p.iter().all(|q| q.y >= y0 - 1e-9 && q.y <= y1 + 1e-9), "rows {y0}–{y1}: a part outside the row, {p:?}");
            total += a;
        }
    }
    let disc = std::f64::consts::PI * 50.0 * 50.0;
    assert!((total - disc).abs() < disc * 0.01, "the parts cover the circle: {total} of {disc}");
}

#[test]
fn opaque_columns_cut_by_rounded_corners_stay_outlines_inside_the_outline() {
    let mut s = Session::new();
    let outer = frame_at(&mut s, None, 0, 0);
    s.execute("node.set", &json!({"id": outer, "props": {"cornerRadius": 50}})).unwrap();
    let inner = frame_at(&mut s, Some(outer), 0, 0);
    let (mut app, ctx) = app(s);
    let shapes = |app: &FigApp| {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
        });
        out.textures_delta.clear();
        out.shapes.into_iter().map(|s| s.shape).collect::<Vec<_>>()
    };
    let before = shapes(&app);
    let opaque = json!({"kind": "columns", "count": 2, "gutter": 20, "color": {"r": 0.0, "g": 1.0, "b": 0.0, "a": 1.0}});
    app.session.execute("grid.add", &json!({"ids": [inner], "grid": opaque})).unwrap();
    let new: Vec<Shape> = shapes(&app).into_iter().filter(|s| !before.contains(s)).collect();
    assert!(!new.is_empty(), "the columns show");
    assert!(new.iter().all(|s| matches!(s, Shape::LineSegment { .. })), "edges only, no fill: {new:?}");
    let (centre, edge) = (app.to_screen(50.0, 50.0), app.to_screen(100.0, 50.0));
    let radius = (edge - centre).length();
    for s in &new {
        if let Shape::LineSegment { points, .. } = s {
            assert!(points.iter().all(|p| (*p - centre).length() <= radius + 0.5), "{points:?} is outside the rounded corner");
        }
    }
}

#[test]
fn fixed_size_bands_reaching_past_their_frame_stay_inside_the_clipping_parent() {
    for kind in ["columns", "rows"] {
        let mut s = Session::new();
        let outer = frame_at(&mut s, None, 0, 0);
        // Wholly inside the outer frame, with bands far wider than itself.
        let inner = id(s.execute("node.create", &json!({"type": "frame", "x": 20, "y": 20, "width": 40, "height": 40, "parent": outer})).unwrap());
        let (mut app, ctx) = app(s);
        let before = drawn_points(&app, &ctx);
        let wide = json!({"kind": kind, "align": "min", "count": 2, "size": 60, "gutter": 10, "offset": 0});
        app.session.execute("grid.add", &json!({"ids": [inner], "grid": wide})).unwrap();
        let grid = added(&before, drawn_points(&app, &ctx));
        assert!(!grid.is_empty(), "{kind}: the bands show");
        let outer_on_screen = Rect::from_two_pos(app.to_screen(0.0, 0.0), app.to_screen(100.0, 100.0)).expand(0.5);
        for p in grid.iter().flatten() {
            assert!(outer_on_screen.contains(*p), "{kind}: {p:?} is outside the clipping parent");
        }
    }
}

#[test]
fn a_line_along_a_strip_boundary_comes_back_once() {
    use figcraft_geom::Point;
    // A circle's outline has a vertex at its middle height, where two strips meet.
    let circle = figcraft_geom::rounded_rect(100.0, 100.0, [50.0; 4], 0.0);
    let clip = super::grid_clip::ClipArea::of(&circle, 0.25);
    let parts = clip.segment(Point::new(-10.0, 50.0), Point::new(110.0, 50.0));
    assert_eq!(parts.len(), 1, "one line, not one per strip: {parts:?}");
    let length = (parts[0].1 - parts[0].0).hypot();
    assert!((length - 100.0).abs() < 0.5, "across the circle: {length}");
}

#[test]
fn a_small_piece_far_from_the_origin_keeps_its_area() {
    let at = |x: f32, y: f32| pos2(10_000.0 + x, 10_000.0 + y);
    let square = [at(0.0, 0.0), at(0.1, 0.0), at(0.1, 0.1), at(0.0, 0.1)];
    let a = super::grid_clip::screen_area(&square);
    assert!((a - 0.01).abs() < 0.001, "a tenth of a point square: {a}");
}

#[test]
fn a_concave_outline_cuts_a_line_into_the_parts_inside_it() {
    use figcraft_geom::{BezPath, Point};
    // A U: a 30 × 30 square with a 10 × 20 notch cut from the middle of its top.
    let mut u = BezPath::new();
    u.move_to((0.0, 0.0));
    for p in [(10.0, 0.0), (10.0, 20.0), (20.0, 20.0), (20.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)] {
        u.line_to(p);
    }
    u.close_path();
    let area = super::grid_clip::ClipArea::of(&u, 0.1);
    let across = area.segment(Point::new(-5.0, 10.0), Point::new(35.0, 10.0));
    assert_eq!(across.len(), 2, "both arms, not the notch: {across:?}");
    assert!(across.iter().all(|(a, b)| a.x.max(b.x) <= 10.0 + 1e-9 || a.x.min(b.x) >= 20.0 - 1e-9));
    let length: f64 = across.iter().map(|(a, b)| (*b - *a).hypot()).sum();
    assert!((length - 20.0).abs() < 1e-9, "the arms' width: {length}");
    // A band over the notch keeps the two arms' parts.
    let band = [Point::new(5.0, 5.0), Point::new(25.0, 5.0), Point::new(25.0, 15.0), Point::new(5.0, 15.0)];
    let parts = area.polygon(&band);
    // Shoelace areas of the parts.
    let area_of = |p: &Vec<Point>| (0..p.len()).map(|i| p[i].to_vec2().cross(p[(i + 1) % p.len()].to_vec2())).sum::<f64>().abs() / 2.0;
    let covered: f64 = parts.iter().map(area_of).sum();
    assert!((covered - 100.0).abs() < 1e-6, "two 5 × 10 parts: {covered}");
}

/// Every point the overlays draw, as if nothing were kept from an earlier frame.
fn drawn_afresh(app: &FigApp) -> Vec<Vec<Pos2>> {
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    drawn_points(app, &ctx)
}

/// The layers found to draw grids and outlines for, as the overlays have them.
fn found(app: &FigApp, ctx: &Context) -> [Arc<[NodeId]>; 2] {
    let ds = app.session.ds().unwrap();
    let boards = super::rulers::boards(&ds.doc, ds.page);
    [grid_layers(ctx, ds, &ds.doc, &boards), outlined_layers(ctx, ds, &ds.doc)]
}

/// What [`found`] is to be: what looking at every layer of the page shown now finds.
fn walked(app: &FigApp) -> [Arc<[NodeId]>; 2] {
    let ds = app.session.ds().unwrap();
    let outlined = |id: &NodeId| ds.doc.node(*id).is_some_and(|n| n.visible && (n.is_mask || n.kind.is_frame_like()));
    [grid_frames(&ds.doc, &super::rulers::boards(&ds.doc, ds.page)).into(), ds.doc.subtree(ds.page).into_iter().filter(outlined).collect()]
}

/// A frame with grids inside another, a plain layer beside it on the page (selected), and every
/// outline of the View menu on.
fn with_grids() -> (FigApp, Context, [NodeId; 3]) {
    let mut s = Session::new();
    let outer = frame_at(&mut s, None, 0, 0);
    let inner = frame_at(&mut s, Some(outer), 10, 10);
    s.execute("grid.add", &json!({"ids": [inner]})).unwrap();
    let loose = id(s.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 50, "height": 50})).unwrap());
    s.execute("select.set", &json!({"ids": [loose]})).unwrap();
    let (mut app, ctx) = app(s);
    let view = &mut app.session.ds_mut().unwrap().view;
    (view.mask_outlines, view.frame_outlines, view.show_slices) = (true, true, true);
    (app, ctx, [outer, inner, loose])
}

#[test]
fn moving_the_view_or_a_layer_does_not_look_for_grids_and_outlines_again() {
    let (mut app, ctx, [_, inner, loose]) = with_grids();
    let first = found(&app, &ctx);
    assert_eq!(*first[0], [inner]);
    let kept = |app: &FigApp| found(app, &ctx).iter().zip(&first).all(|(a, b)| Arc::ptr_eq(a, b));
    app.session.execute("view.zoomIn", &json!({})).unwrap();
    app.session.ds_mut().unwrap().view.cx += 40.0;
    app.session.ds_mut().unwrap().revision += 1;
    assert!(kept(&app), "the view moved");
    let start = app.session.doc().unwrap().clone();
    let ev = |kind, x, y| PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) };
    app.session.pointer(&ev(PointerKind::Down, 325.0, 25.0)).unwrap();
    for x in [345.0, 365.0] {
        app.session.pointer(&ev(PointerKind::Move, x, 65.0)).unwrap();
        assert!(kept(&app), "a drag that only moves a layer");
        assert_eq!(drawn_points(&app, &ctx), drawn_afresh(&app));
    }
    assert_ne!(app.session.doc().unwrap().node(loose), start.node(loose), "the drag moved it");
}

#[test]
fn every_change_to_what_has_grids_and_outlines_shows_at_once() {
    type Change = Box<dyn Fn(&mut FigApp)>;
    let (mut app, ctx, [outer, inner, loose]) = with_grids();
    let run = |id: &'static str, params: Value| -> Change {
        Box::new(move |app: &mut FigApp| {
            app.session.execute(id, &params).unwrap();
        })
    };
    // During a gesture, made on the document as the gesture began.
    let preview = |f: fn(&mut figcraft_doc::Document, [NodeId; 3])| -> Change {
        Box::new(move |app: &mut FigApp| {
            app.session.begin_interaction("test").unwrap();
            app.session
                .preview(|doc, _| {
                    f(doc, [outer, inner, loose]);
                    Ok(())
                })
                .unwrap();
        })
    };
    let changes: Vec<(&str, Change)> = vec![
        ("a hidden container", run("node.set", json!({"id": outer, "props": {"visible": false}}))),
        ("undo", run("edit.undo", json!({}))),
        ("a grid added", run("grid.add", json!({"ids": [outer]}))),
        ("a grid changed", run("node.set", json!({"id": outer, "props": {"grids": [{"kind": "columns", "count": 3}]}}))),
        ("the last grid removed", run("node.set", json!({"id": outer, "props": {"grids": []}}))),
        ("a layer added", run("frame.create", json!({"x": 200, "y": 0, "width": 40, "height": 40, "parent": outer}))),
        ("a mask", run("node.set", json!({"id": loose, "props": {"isMask": true}}))),
        ("the focus view", run("dev.focus", json!({"id": outer}))),
        ("the focus view left", run("dev.unfocus", json!({}))),
        ("hiding in a gesture", preview(|doc, [outer, ..]| doc.node_mut(outer).unwrap().visible = false)),
        ("removing in a gesture", preview(|doc, [_, inner, _]| doc.remove(inner).unwrap())),
        ("reparenting in a gesture", preview(|doc, [_, inner, loose]| doc.reparent(inner, doc.node(loose).unwrap().parent.unwrap(), None).unwrap())),
        ("grids taken off in a gesture", preview(|doc, [_, inner, _]| doc.node_mut(inner).unwrap().grids.clear())),
        ("a mask taken off in a gesture", preview(|doc, [.., loose]| doc.node_mut(loose).unwrap().is_mask = false)),
        ("the gesture cancelled", Box::new(|app: &mut FigApp| app.session.cancel_interaction().unwrap())),
        ("a layer selected", run("select.set", json!({"ids": [inner]}))),
        ("a layer deleted", run("edit.delete", json!({}))),
        ("another page", run("page.add", json!({}))),
    ];
    let mut before = drawn_points(&app, &ctx);
    for (what, change) in changes {
        change(&mut app);
        let after = drawn_points(&app, &ctx);
        assert_eq!(after, drawn_afresh(&app), "{what}: as if nothing were kept");
        assert_ne!(after, before, "{what} shows");
        assert_eq!(found(&app, &ctx), walked(&app), "{what}: what a walk of the page finds");
        before = after;
    }
}

#[test]
fn each_outline_of_the_view_menu_shows_as_soon_as_it_is_turned_on() {
    let (mut app, ctx, [.., loose]) = with_grids();
    app.session.execute("node.set", &json!({"id": loose, "props": {"isMask": true}})).unwrap();
    app.session.execute("node.create", &json!({"type": "slice", "x": 400, "y": 0, "width": 50, "height": 50})).unwrap();
    let show = |app: &mut FigApp, [masks, frames, slices]: [bool; 3]| {
        let view = &mut app.session.ds_mut().unwrap().view;
        (view.mask_outlines, view.frame_outlines, view.show_slices) = (masks, frames, slices);
    };
    show(&mut app, [false; 3]);
    let mut before = drawn_points(&app, &ctx).len();
    for on in [[true, false, false], [true, true, false], [true; 3]] {
        show(&mut app, on);
        let after = drawn_points(&app, &ctx);
        assert_eq!(after, drawn_afresh(&app));
        assert!(after.len() > before, "one more outlined: {on:?}");
        before = after.len();
    }
}

#[test]
fn the_simplify_preview_draws_the_grids_of_the_document_it_shows() {
    let (mut app, ctx, [_, inner, _]) = with_grids();
    let plain = drawn_points(&app, &ctx);
    let (base, selection) = (app.session.ds().unwrap().doc.clone(), app.session.selection());
    let mut shown = (*base).clone();
    shown.node_mut(inner).unwrap().grids.clear();
    app.canvas.simplify = Some(super::SimplifyPreview { base, selection, amount: 1.0, shown: Arc::new(shown) });
    let preview = drawn_points(&app, &ctx);
    assert_ne!(preview, plain);
    assert_eq!(preview, drawn_afresh(&app));
    app.canvas.simplify = None;
    assert_eq!(drawn_points(&app, &ctx), plain, "the file's own again");
}
