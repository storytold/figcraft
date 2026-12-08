//! Layout grids show on every frame that has them, not only on the page's top-level frames
//! (#3221): a frame nested in another frame or in a group draws its grids, and a hidden container
//! hides them.

use egui::{Color32, Context, Rect, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use super::selection_cache_tests::drawn;
use crate::theme::set_canvas_page;
use crate::{FigApp, NoServices};

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn frame(s: &mut Session, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"type": "frame", "x": 20, "y": 20, "width": 100, "height": 100});
    if let Some(parent) = parent {
        p["parent"] = json!(parent.0);
    }
    id(s.execute("node.create", &p).unwrap())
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
    for (f, kind) in [(inner, "grid"), (deeper, "columns")] {
        app.session.execute("grid.add", &json!({"ids": [f], "grid": {"kind": kind}})).unwrap();
        let after = drawn(&app, &ctx);
        assert!(after > before, "a {kind} layout grid on a nested frame draws");
        before = after;
    }
    app.session.execute("view.layoutGrids", &json!({})).unwrap();
    assert!(drawn(&app, &ctx) < before, "hiding layout grids hides the nested ones");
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
