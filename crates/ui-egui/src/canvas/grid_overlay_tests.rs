//! Layout grids show on every frame that has them, not only on the page's top-level frames
//! (#3221): a frame nested in another frame or in a group draws its grids, a hidden container or
//! grid hides them, and a frame that clips its content cuts its nested frames' grids to its box.

use egui::{Color32, Context, LayerId, Rect, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use super::overlays::overlays;
use super::rulers::grid_layers;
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

/// How many shapes the canvas overlays draw clipped to inside `r` (screen points).
fn drawn_within(app: &FigApp, ctx: &Context, r: Rect) -> usize {
    let mut out = ctx.run_ui(Default::default(), |ui| {
        overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
    });
    out.textures_delta.clear();
    out.shapes.iter().filter(|s| r.expand(0.5).contains_rect(s.clip_rect)).count()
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
    assert!(grid_layers(&doc(&app), app.session.page().unwrap()).iter().all(|(c, _)| *c != outside));

    app.session.execute("grid.add", &json!({"ids": [partly]})).unwrap();
    let all = drawn(&app, &ctx);
    assert!(all > before, "a partly clipped frame draws its grids");
    assert_eq!(all - before, drawn_within(&app, &ctx, outer_on_screen) - within_before, "cut to the clipping frame's box");

    // The outer frame no longer clips: the nested grids are not cut, and the one outside shows.
    app.session.execute("node.set", &json!({"id": outer, "props": {"clip": false}})).unwrap();
    let layers = grid_layers(&doc(&app), app.session.page().unwrap());
    assert!(layers.iter().any(|(c, k)| *c == outside && k.is_none()));
    assert!(layers.iter().any(|(c, k)| *c == partly && k.is_none()));
    assert!(drawn(&app, &ctx) > all, "the frame outside draws its grids too");
    assert_eq!(drawn_within(&app, &ctx, outer_on_screen), within_before, "nothing is cut to the outer frame");
}
