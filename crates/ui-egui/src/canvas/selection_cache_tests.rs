//! The selection overlay's geometry and the Design panel's values are kept for the frames that
//! show the same (#1571), made again on every input they show (an edit, the selection, zoom, pan,
//! the canvas's place, the theme's overlay green), and the same as when made afresh; what they
//! don't keep (the hover and drop-target highlight) shows on the next frame.

use std::sync::Arc;

use egui::{Color32, Context, LayerId, Painter, Rect, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use super::overlays::{SelectionGeometry, overlays, selection_geometry};
use crate::theme::{Tokens, set_canvas_page};
use crate::{FigApp, NoServices};
use figcraft_engine::tools::{PointerEvent, PointerKind};

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// Three rectangles (the middle one rounded, outlined along its corners) selected, and a fourth
/// that isn't, on a light page.
fn setup() -> (FigApp, Context, Vec<NodeId>) {
    let mut s = Session::new();
    let mut ids = Vec::new();
    for x in [0, 80, 160, 240] {
        ids.push(id(s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 50, "height": 50})).unwrap()));
    }
    let radii = json!({"topLeftRadius": 12, "topRightRadius": 12, "bottomRightRadius": 12, "bottomLeftRadius": 12});
    s.execute("node.set", &json!({"id": ids[1], "props": radii})).unwrap();
    s.execute("select.set", &json!({"ids": ids[..3]})).unwrap();
    let mut app = FigApp::new(s, Box::new(NoServices));
    app.canvas.rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    (app, ctx, ids)
}

fn geometry(app: &FigApp, ctx: &Context) -> SelectionGeometry {
    let ds = app.session.ds().unwrap();
    selection_geometry(app, &Painter::new(ctx.clone(), LayerId::background(), Rect::EVERYTHING), &ds.doc.clone(), &ds.selection.clone())
}

/// The geometry made with nothing kept, on a page of colour `page`.
fn fresh(app: &FigApp, page: Color32) -> SelectionGeometry {
    let ctx = Context::default();
    set_canvas_page(&ctx, page);
    geometry(app, &ctx)
}

fn kept(a: &SelectionGeometry, b: &SelectionGeometry) -> bool {
    Arc::ptr_eq(&a.outlines, &b.outlines)
}

#[test]
fn an_unchanged_frame_reuses_the_selection_geometry() {
    let (app, ctx, _) = setup();
    let first = geometry(&app, &ctx);
    assert_eq!(first.outlines.len(), 3);
    assert!(kept(&first, &geometry(&app, &ctx)));
    assert_eq!(first, fresh(&app, Color32::WHITE));
}

#[test]
fn a_kept_value_does_not_keep_its_document_alive() {
    let (app, ctx, _) = setup();
    let doc = app.session.ds().unwrap().doc.clone();
    let holders = Arc::strong_count(&doc);
    geometry(&app, &ctx);
    assert_eq!(Arc::strong_count(&doc), holders);
}

type Change = Box<dyn Fn(&mut FigApp, &Context)>;

#[test]
fn every_input_the_geometry_shows_makes_it_again() {
    let (mut app, ctx, ids) = setup();
    let (a, b) = (ids[0], ids[1]);
    let changes: Vec<(&str, Change)> = vec![
        (
            "an edit",
            Box::new(move |app: &mut FigApp, _: &Context| {
                app.set_props(&[b], json!({"x": 90}));
            }),
        ),
        (
            "the selection",
            Box::new(move |app: &mut FigApp, _: &Context| {
                app.session.execute("select.set", &json!({"ids": [a, b]})).unwrap();
            }),
        ),
        ("zoom", Box::new(|app: &mut FigApp, _: &Context| app.session.ds_mut().unwrap().view.zoom *= 2.0)),
        ("pan", Box::new(|app: &mut FigApp, _: &Context| app.session.ds_mut().unwrap().view.cx += 30.0)),
        ("the canvas moving", Box::new(|app: &mut FigApp, _: &Context| app.canvas.rect = app.canvas.rect.translate(vec2(40.0, 0.0)))),
        ("the theme", Box::new(|_: &mut FigApp, ctx: &Context| set_canvas_page(ctx, Color32::BLACK))),
    ];
    let mut page = Color32::WHITE;
    for (what, change) in changes {
        let before = geometry(&app, &ctx);
        change(&mut app, &ctx);
        if what == "the theme" {
            page = Color32::BLACK;
            assert_ne!(crate::theme::canvas_accent(&ctx), before.col, "a dark page takes the other green");
        }
        let after = geometry(&app, &ctx);
        assert!(!kept(&before, &after), "{what}");
        assert_ne!(before, after, "{what}");
        assert_eq!(after, fresh(&app, page), "{what}: as if nothing were kept");
        assert!(kept(&after, &geometry(&app, &ctx)), "{what}: kept again");
    }
}

/// How many shapes one frame of the canvas overlays draws.
pub(super) fn drawn(app: &FigApp, ctx: &Context) -> usize {
    let mut out = ctx.run_ui(Default::default(), |ui| {
        overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
    });
    out.textures_delta.clear();
    out.shapes.len()
}

#[test]
fn the_hover_and_drop_highlights_show_over_kept_geometry() {
    let (mut app, ctx, ids) = setup();
    let other = ids[3];
    let plain = drawn(&app, &ctx);
    let first = geometry(&app, &ctx);
    app.session.ds_mut().unwrap().hover = Some(other);
    assert_eq!(drawn(&app, &ctx), plain + 1, "the hovered layer's outline");
    assert!(kept(&first, &geometry(&app, &ctx)), "the hover isn't part of the selection's geometry");
    app.session.ds_mut().unwrap().hover = None;
    app.session.tool.overlay.drop_target = Some(other);
    assert_eq!(drawn(&app, &ctx), plain + 1, "the drop target's outline");
    app.session.tool.overlay.drop_target = None;
    assert_eq!(drawn(&app, &ctx), plain);
}

#[test]
fn the_design_panels_instance_facts_follow_edits_and_the_selection() {
    let mut s = Session::new();
    let f = id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    id(s.execute("node.create", &json!({"type": "rectangle", "x": 10, "y": 10, "width": 20, "height": 20, "parent": f})).unwrap());
    let main = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let inst = id(s.execute("instance.create", &json!({"component": main, "x": 300, "y": 0})).unwrap());
    let child = s.doc().unwrap().node(inst).unwrap().children[0];
    let ctx = Context::default();
    let facts = |s: &Session| {
        let ds = s.ds().unwrap();
        crate::right::in_instance(&ctx, &ds.doc.clone(), &ds.selection.clone())
    };
    let facts_of = |s: &mut Session, ids: Value| {
        s.execute("select.set", &json!({"ids": ids})).unwrap();
        let f = facts(s);
        (f.any, f.nested)
    };
    assert_eq!(facts_of(&mut s, json!([main])), (false, false));
    assert_eq!(facts_of(&mut s, json!([inst])), (true, false));
    assert_eq!(facts_of(&mut s, json!([inst, child])), (true, true));
    assert_eq!(facts_of(&mut s, json!([inst])), (true, false));
    s.execute("component.detach", &json!({"ids": [inst]})).unwrap();
    assert!(s.doc().unwrap().node(inst).is_some(), "detaching keeps the layer");
    assert_eq!(s.ds().unwrap().selection, vec![inst], "and the selection");
    assert_eq!(facts(&s), crate::right::InInstance { any: false, nested: false }, "an edit");
}

#[test]
fn the_position_fields_follow_edits_and_the_selection() {
    let (mut app, ctx, ids) = setup();
    let x = |app: &FigApp| {
        let ds = app.session.ds().unwrap();
        crate::right::position_values(&ctx, &ds.doc.clone(), &ds.selection.clone()).x
    };
    assert_eq!(x(&app), None, "mixed");
    app.session.execute("select.set", &json!({"ids": [ids[1]]})).unwrap();
    assert_eq!(x(&app), Some(80.0), "the selection");
    app.set_props(&[ids[1]], json!({"x": 90}));
    assert_eq!(x(&app), Some(90.0), "an edit");
}

/// The visual box of every shape one frame of the canvas overlays draws, in drawing order.
fn boxes(app: &FigApp, ctx: &Context) -> Vec<Rect> {
    let mut out = ctx.run_ui(Default::default(), |ui| {
        overlays(app, &ui.ctx().layer_painter(LayerId::background()), &Tokens::light());
    });
    out.textures_delta.clear();
    out.shapes.iter().map(|s| s.shape.visual_bounding_rect()).collect()
}

/// A drag of the selection held at (`x`, `y`) on the page, from (10, 10); snapping is off (Cmd).
fn drag_to(app: &mut FigApp, x: f64, y: f64) {
    let ev = |kind, x, y| PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) };
    if app.session.ds().unwrap().interaction.is_none() {
        app.session.pointer(&ev(PointerKind::Down, 10.0, 10.0)).unwrap();
    }
    app.session.pointer(&ev(PointerKind::Move, x, y)).unwrap();
}

#[test]
fn a_move_shifts_the_geometry_kept_from_where_it_started() {
    let (mut app, ctx, _) = setup();
    let start = app.session.ds().unwrap().doc.clone();
    drag_to(&mut app, 47.0, 71.0);
    assert_eq!(app.session.ds().unwrap().interaction.as_ref().and_then(|i| i.moved_by), Some((37.0, 61.0)));
    let moving = boxes(&app, &ctx);
    let first = selection_geometry(&app, &Painter::new(ctx.clone(), LayerId::background(), Rect::EVERYTHING), &start, &app.session.selection());
    drag_to(&mut app, 57.0, 91.0);
    let again = boxes(&app, &ctx);
    let kept_since = selection_geometry(&app, &Painter::new(ctx.clone(), LayerId::background(), Rect::EVERYTHING), &start, &app.session.selection());
    assert!(kept(&first, &kept_since), "the geometry where the move started is kept for it");
    // What shows is what the moved document shows when nothing is kept, to a hundredth of a point.
    let mut fresh = FigApp::new(Session::new(), Box::new(NoServices));
    fresh.canvas.rect = app.canvas.rect;
    {
        let (ds, now) = (fresh.session.ds_mut().unwrap(), app.session.ds().unwrap());
        (ds.doc, ds.selection, ds.view) = (now.doc.clone(), now.selection.clone(), now.view.clone());
    }
    let ctx2 = Context::default();
    set_canvas_page(&ctx2, Color32::WHITE);
    let want = boxes(&fresh, &ctx2);
    assert_eq!(again.len(), want.len());
    for (got, want) in again.iter().zip(&want) {
        assert!((got.min - want.min).length() < 0.01 && (got.max - want.max).length() < 0.01, "{got:?} != {want:?}");
    }
    assert_ne!(moving, again, "the second move shows further on");
}

#[test]
fn the_gesture_start_stands_in_only_while_the_selection_is_only_moved() {
    let (mut app, _, _) = setup();
    let start = app.session.ds().unwrap().doc.clone();
    assert!(crate::selection_cache::moved(app.session.ds().unwrap()).is_none(), "no gesture");
    drag_to(&mut app, 30.0, 10.0);
    let (base, d) = crate::selection_cache::moved(app.session.ds().unwrap()).expect("a plain move");
    assert!(Arc::ptr_eq(&base, &start) && d == (20.0, 0.0));
    // The selection changing under the gesture: the start no longer stands in.
    app.session.ds_mut().unwrap().selection.pop();
    assert!(crate::selection_cache::moved(app.session.ds().unwrap()).is_none());
}

#[test]
fn the_align_buttons_are_off_for_a_layer_in_an_auto_layout_flow() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    let kid = id(s.execute("shape.rectangle", &json!({"parent": f, "x": 0, "y": 0, "width": 20, "height": 20})).unwrap());
    s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "padding": 0, "gap": 0}})).unwrap();
    s.execute("select.set", &json!({"ids": [kid]})).unwrap();
    let app = FigApp::new(s, Box::new(NoServices));
    let ctx = Context::default();
    let ds = app.session.ds().unwrap();
    let pv = crate::right::position_values(&ctx, &ds.doc.clone(), &ds.selection.clone());
    assert!(!pv.can_align, "Align is greyed out");
    assert!(pv.align_blocked, "and the tip says the frame places the layer");
}

#[test]
fn scale_handles_follow_each_displayed_fill_while_the_next_render_is_pending() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (mut app, ctx, ids) = setup();
    let id = ids[0];
    app.set_props(&[id], json!({"fill": "#ff0000"}));
    app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    app.session.execute("tool.scale", &json!({})).unwrap();
    let render = |app: &FigApp| {
        let ds = app.session.ds().unwrap();
        let mut job = job(&ds.doc, ds.page, ds.uid, view_at((50.0, 50.0), 1.0, 200, 200));
        job.scale_hint = app.session.tool.overlay.scale;
        render_now(&job).unwrap()
    };
    let assert_handle = |app: &FigApp, corner| {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            overlays(app, ui.painter(), &Tokens::light());
        });
        out.textures_delta.clear();
        assert!(
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.center() == corner && r.fill == Color32::WHITE)),
            "the bottom-right handle stays on the displayed fill"
        );
        out.shapes
    };
    let corner = |app: &FigApp| {
        let b = app.session.doc().unwrap().world_bounds(id).unwrap();
        app.to_screen(b.x1, b.y1)
    };
    let fill_corner = |app: &FigApp, image: &crate::render_worker::Done| {
        let pixels = image.image.whole().unwrap();
        let last = pixels.pixels.iter().rposition(|c| *c == Color32::RED).expect("red rectangle");
        let x = (last % pixels.size[0] + 1) as f64;
        let y = (last / pixels.size[0] + 1) as f64;
        app.to_screen(image.view.origin.0 + x / image.view.scale, image.view.origin.1 + y / image.view.scale)
    };
    let mut image = render(&app);
    app.session.pointer(&PointerEvent::at(PointerKind::Down, 50.0, 50.0, 1.0)).unwrap();
    for (next, release) in [(100.0, false), (75.0, true)] {
        let shown = fill_corner(&app, &image);
        app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
        app.session.pointer(&PointerEvent::at(PointerKind::Move, next, next, 1.0)).unwrap();
        assert_ne!(shown, corner(&app));
        assert_handle(&app, shown);
        image = render(&app);
        if release {
            app.session.pointer(&PointerEvent::at(PointerKind::Up, next, next, 1.0)).unwrap();
            assert_handle(&app, shown);
            let alt = egui::Modifiers::ALT;
            super::input::send(&mut app, &ctx, PointerKind::Down, shown, &alt);
            assert_handle(&app, shown);
            app.session.ds_mut().unwrap().view.snap_objects = false;
            let before = corner(&app);
            let to = shown - vec2(10.0, 10.0);
            super::input::send(&mut app, &ctx, PointerKind::Move, to, &alt);
            let active = app.session.tool.overlay.scale.expect("pressing the displayed corner scales again");
            let retained = app.canvas.tex_scale.unwrap();
            assert_eq!(retained.factor, 2.0);
            assert_ne!(active.pivot, retained.pivot);
            let shapes = assert_handle(&app, shown);
            assert!(!shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().ends_with(" · 2x"))));
            let pivot = app.to_screen(active.pivot[0], active.pivot[1]);
            assert!(shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.center == pivot && c.fill == Color32::WHITE)));
            super::input::send(&mut app, &ctx, PointerKind::Up, to, &alt);
            assert!(corner(&app).x < before.x, "an inward drag shrinks the committed rectangle");
            image = render(&app);
        }
    }
    app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
    assert_handle(&app, corner(&app));
}

#[test]
fn scale_snap_guides_wait_for_the_snapped_frame() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (mut app, ctx, ids) = setup();
    app.session.execute("select.set", &json!({"ids": [ids[0]]})).unwrap();
    app.session.execute("tool.scale", &json!({})).unwrap();
    app.session.ds_mut().unwrap().view.snap_objects = true;
    let show_frame = |app: &mut FigApp| {
        let ds = app.session.ds().unwrap();
        let job = job(&ds.doc, ds.page, ds.uid, view_at((50.0, 50.0), 1.0, 200, 200));
        app.canvas.take_render(&ctx, render_now(&job).unwrap(), egui::TextureOptions::LINEAR);
    };
    let has_guide = |app: &FigApp| {
        let t = Tokens::light();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            overlays(app, ui.painter(), &t);
        });
        out.textures_delta.clear();
        out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == t.guide))
    };
    show_frame(&mut app);
    app.session.pointer(&PointerEvent::at(PointerKind::Down, 50.0, 50.0, 1.0)).unwrap();
    app.session.pointer(&PointerEvent::at(PointerKind::Move, 80.0, 80.0, 1.0)).unwrap();
    assert!(!app.session.tool.overlay.guides.is_empty(), "the corner snapped to the next rectangle");
    assert!(!has_guide(&app), "the displayed corner has not reached the target");
    show_frame(&mut app);
    assert!(has_guide(&app), "the guide appears with the snapped corner");
}

#[test]
fn scale_handles_follow_a_restored_page_and_its_zoom_preview() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::{preview_with, render_now};

    let (mut app, ctx, ids) = setup();
    let id = ids[0];
    app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    app.session.execute("tool.scale", &json!({})).unwrap();
    let at = |app: &FigApp, zoom| {
        let ds = app.session.ds().unwrap();
        job(&ds.doc, ds.page, ds.uid, view_at((50.0, 50.0), zoom, 200, 200))
    };
    let old = at(&app, 2.0);
    app.canvas.take_render(&ctx, render_now(&old).unwrap(), egui::TextureOptions::LINEAR);
    let before = boxes(&app, &ctx);
    for (kind, xy) in [(PointerKind::Down, 50.0), (PointerKind::Move, 100.0), (PointerKind::Up, 100.0)] {
        app.session.pointer(&PointerEvent::at(kind, xy, xy, 1.0)).unwrap();
    }
    app.canvas.switch_to((old.uid, NodeId(old.page.0 + 100)));
    app.canvas.switch_to((old.uid, old.page));
    assert_eq!(boxes(&app, &ctx), before, "the cached page still shows the original rectangle");

    let wide = at(&app, 1.0);
    let coarse = preview_with(&wide, &mut Default::default()).unwrap();
    app.canvas.take_render(&ctx, coarse, egui::TextureOptions::LINEAR);
    assert!(app.canvas.sharper().is_none(), "the old sharp rectangle must not cover the scaled preview");
    let scaled = boxes(&app, &ctx);
    assert_ne!(scaled, before);
    app.canvas.take_render(&ctx, render_now(&wide).unwrap(), egui::TextureOptions::LINEAR);
    assert_eq!(boxes(&app, &ctx), scaled);
}

#[test]
fn scale_discards_old_surround_strips_when_the_main_fill_shrinks() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::{Surround, render_now};

    let (mut app, ctx, ids) = setup();
    let id = ids[0];
    app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    app.session.execute("tool.scale", &json!({})).unwrap();
    let at = |app: &FigApp| {
        let ds = app.session.ds().unwrap();
        job(&ds.doc, ds.page, ds.uid, view_at((15.0, 15.0), 1.0, 40, 40))
    };
    app.canvas.rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(40.0, 40.0));
    let view = &mut app.session.ds_mut().unwrap().view;
    (view.cx, view.cy, view.vw, view.vh, view.zoom) = (15.0, 15.0, 40.0, 40.0, 1.0);
    assert!(!app.canvas.rect.contains(app.to_screen(45.0, 45.0)));
    let mut surround = Surround::default();
    let old = at(&app);
    app.canvas.take_render(&ctx, render_now(&old).unwrap(), egui::TextureOptions::LINEAR);
    app.canvas.take_surround(&ctx, surround.render(&old).unwrap());
    app.session.ds_mut().unwrap().view.snap_objects = false;
    for (kind, xy) in [(PointerKind::Down, 50.0), (PointerKind::Move, 25.0), (PointerKind::Up, 25.0)] {
        app.session.pointer(&PointerEvent::at(kind, xy, xy, 1.0)).unwrap();
    }
    app.session.ds_mut().unwrap().view.zoom = 0.5;
    let strip = app.to_screen(45.0, 45.0);
    assert!(app.canvas.rect.contains(strip));
    assert!(app.session.doc().unwrap().world_bounds(id).unwrap().x1 < 45.0);
    assert!(super::surround_image(&app, 1.0).unwrap().1.contains(strip), "the old surround covers the exposed fill");
    let scaled = at(&app);
    app.canvas.take_render(&ctx, render_now(&scaled).unwrap(), egui::TextureOptions::LINEAR);
    assert!(super::surround_image(&app, 1.0).is_none(), "the scaled fill cannot show the old strip");
    app.canvas.take_surround(&ctx, surround.render(&scaled).unwrap());
    assert!(super::surround_image(&app, 1.0).unwrap().1.contains(strip));
}

#[test]
fn a_distant_edit_keeps_surround_pixels_visible_after_a_pan() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::Worker;
    use std::time::{Duration, Instant};

    figcraft_text::scan_system_fonts();
    let (mut app, ctx, ids) = setup();
    app.canvas.rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(40.0, 40.0));
    let view = &mut app.session.ds_mut().unwrap().view;
    (view.cx, view.cy, view.vw, view.vh, view.zoom) = (15.0, 15.0, 40.0, 40.0, 1.0);
    let mut worker = Worker::new(ctx.clone());
    let mut render = |app: &mut FigApp| {
        let ds = app.session.ds().unwrap();
        worker.submit(job(&ds.doc, ds.page, ds.uid, view_at((15.0, 15.0), 1.0, 40, 40)));
        let start = Instant::now();
        while worker.in_flight() {
            assert!(start.elapsed() < Duration::from_secs(60), "render timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        let main = worker.poll().unwrap();
        assert!(Arc::ptr_eq(&main.doc, &ds.doc));
        app.canvas.take_render(&ctx, main, egui::TextureOptions::LINEAR);
        if let Some(around) = worker.surround() {
            app.canvas.take_surround(&ctx, around);
        }
    };
    render(&mut app);
    app.set_props(&[ids[3]], json!({"x": 250}));
    render(&mut app);
    app.session.ds_mut().unwrap().view.cx += 15.0;
    let strip = app.to_screen(45.0, 15.0);
    assert!(app.canvas.rect.contains(strip));
    assert!(super::surround_image(&app, 1.0).is_some_and(|(_, rect)| rect.contains(strip)));
}

#[test]
fn rotation_handles_follow_the_presented_frame_through_release_and_regrab() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (mut app, ctx, ids) = setup();
    let id = ids[0];
    app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    let send = |app: &mut FigApp, kind, x, y| {
        let p = app.to_screen(x, y);
        super::input::send(app, &ctx, kind, p, &egui::Modifiers::NONE);
    };
    let present = |app: &mut FigApp| {
        let ds = app.session.ds().unwrap();
        let image = render_now(&job(&ds.doc, ds.page, ds.uid, view_at((50.0, 50.0), 1.0, 200, 200))).unwrap();
        app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
    };
    let check = |app: &FigApp, pending| {
        let corner = |doc| figcraft_engine::tools::selection_box(doc, &[id]).unwrap()[2];
        let shown = corner(app.canvas.tex_doc.as_deref().unwrap());
        assert_eq!(shown != corner(app.session.doc().unwrap()), pending);
        let at = app.to_screen(shown.x, shown.y);
        let mut out = ctx.run_ui(Default::default(), |ui| {
            overlays(app, ui.painter(), &Tokens::light());
        });
        out.textures_delta.clear();
        assert!(
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect.center().distance(at) < 0.1 && r.fill == Color32::WHITE)),
            "the handle stays on the presented corner at {at:?}"
        );
    };
    present(&mut app);
    send(&mut app, PointerKind::Down, 58.0, 58.0);
    send(&mut app, PointerKind::Move, 25.0, 72.0);
    check(&app, true);
    present(&mut app);
    send(&mut app, PointerKind::Move, -5.0, 61.0);
    check(&app, true);
    send(&mut app, PointerKind::Up, -5.0, 61.0);
    check(&app, true);
    send(&mut app, PointerKind::Down, 25.0, 72.0);
    assert_eq!(app.session.ds().unwrap().interaction.as_ref().unwrap().label, "Rotate");
    check(&app, true);
    send(&mut app, PointerKind::Up, 25.0, 72.0);
    present(&mut app);
    check(&app, false);
}

#[test]
fn resizing_a_still_displayed_corner_after_rotation_uses_only_the_drag_distance() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (mut app, ctx, ids) = setup();
    let id = ids[0];
    app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    let ds = app.session.ds_mut().unwrap();
    ds.view.snap_objects = false;
    ds.view.snap_pixel = false;
    let image = render_now(&job(&ds.doc, ds.page, ds.uid, view_at((50.0, 50.0), 1.0, 200, 200))).unwrap();
    app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
    let send = |app: &mut FigApp, kind, x, y| {
        let p = app.to_screen(x, y);
        super::input::send(app, &ctx, kind, p, &egui::Modifiers::NONE);
    };
    send(&mut app, PointerKind::Down, 58.0, 58.0);
    send(&mut app, PointerKind::Move, 25.0, 72.0);
    send(&mut app, PointerKind::Up, 25.0, 72.0);
    let corners = |app: &FigApp| figcraft_engine::tools::selection_box(app.session.doc().unwrap(), &[id]).unwrap();
    let rotated = corners(&app);
    // The texture hasn't caught up. Its lower right corner is still at (50, 50).
    send(&mut app, PointerKind::Down, 50.0, 50.0);
    assert_eq!(app.session.ds().unwrap().interaction.as_ref().unwrap().label, "Resize");
    let held = super::displayed_handle_doc(&app).is_some();
    send(&mut app, PointerKind::Move, 56.0, 58.0);
    send(&mut app, PointerKind::Up, 56.0, 58.0);
    let resized = corners(&app);
    let delta = resized[2] - rotated[2];
    assert!((delta.x - 6.0).abs() < 0.01 && (delta.y - 8.0).abs() < 0.01, "{delta:?}");
    assert!(rotated[0].distance(resized[0]) < 0.01);
    assert!(held, "the displayed box stays put until the first move");
    assert!(super::displayed_handle_doc(&app).is_none());
}

/// One pass of the canvas's pink handles, as `canvas::show` runs them: the pointer's input, then
/// the selection's overlay and the handles. Returns what they paint.
fn handle_pass(app: &mut FigApp, ctx: &Context, at: egui::Pos2, down: Option<bool>) -> Vec<egui::Shape> {
    let mut events = vec![egui::Event::PointerMoved(at)];
    let button = egui::PointerButton::Primary;
    events.extend(down.map(|pressed| egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE }));
    let input = egui::RawInput { screen_rect: Some(app.canvas.rect), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        if !crate::selection_spacing::input(app, ctx, Some(at), true, false) {
            crate::handles::input(app, ctx, at);
        }
        super::follow_handle_drag(app, ctx);
        overlays(app, ui.painter(), &Tokens::light());
        crate::handles::draw(app, ui.painter());
        crate::selection_spacing::draw(app, ui.painter());
    });
    out.textures_delta.clear();
    crate::live_tests::flat(&out.shapes)
}

/// Dragging a pink handle edits the document ahead of the pixels: the selection's outlines and
/// the handles stay on the layers as shown, through the release, until its pixels arrive (#4282).
#[test]
fn layout_handle_drags_draw_over_the_presented_frame() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    // The handle's press and drag in page units, for the gap between two of three layers, a
    // layer's reorder ring, an auto layout frame's left padding and the gap between its items; and
    // where the handle goes with the drag.
    for (what, from, to, after) in [
        ("Spacing", (65.0, 25.0), (85.0, 25.0), 75.0),
        ("Reorder selection", (25.0, 25.0), (105.0, 25.0), 105.0),
        ("Padding", (10.0, 45.0), (30.0, 45.0), 20.0),
        ("Gap", (75.0, 45.0), (95.0, 45.0), 85.0),
    ] {
        let (mut app, ctx, ids) = setup();
        if matches!(what, "Padding" | "Gap") {
            let auto = json!({"layout": "horizontal", "padding": 20, "gap": 10});
            let frame = id(app.session.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 90, "props": auto})).unwrap());
            app.session.execute("node.reparent", &json!({"ids": ids[..2], "parent": frame})).unwrap();
            app.session.execute("select.set", &json!({"ids": [frame]})).unwrap();
        }
        let present = |app: &mut FigApp| {
            let ds = app.session.ds().unwrap();
            let image = render_now(&job(&ds.doc, ds.page, ds.uid, view_at((100.0, 50.0), 1.0, 400, 200))).unwrap();
            app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
        };
        present(&mut app);
        let (before, after) = (app.to_screen(from.0, from.1), app.to_screen(after, from.1));
        let (from, to) = (app.to_screen(from.0, from.1), app.to_screen(to.0, to.1));
        handle_pass(&mut app, &ctx, from, None);
        let still = handle_pass(&mut app, &ctx, from, Some(true));
        assert_eq!(app.session.ds().unwrap().interaction.as_ref().map(|i| i.label.to_string()).as_deref(), Some(what));
        let held = super::displayed_handle_doc(&app).is_some();
        assert!(!held, "{what}: nothing changed yet");

        let selection_drawn = |app: &FigApp, shapes: &[egui::Shape], doc: &figcraft_doc::Document| {
            app.session.selection().iter().all(|id| {
                let b = doc.world_bounds(*id).unwrap();
                let (a, z) = (app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
                shapes.iter().any(|s| {
                    let r = s.visual_bounding_rect();
                    (r.min - a).length() < 3.0 && (r.max - z).length() < 3.0
                })
            })
        };
        // The pink handle itself, by its middle.
        let handle_at = |shapes: &[egui::Shape], at: egui::Pos2| {
            shapes.iter().any(|s| {
                let pink = match s {
                    egui::Shape::LineSegment { stroke, .. } => stroke.color == crate::handles::PINK && stroke.width == 3.0,
                    egui::Shape::Circle(c) => c.fill == crate::handles::PINK,
                    egui::Shape::Rect(r) => r.fill == Tokens::get(&ctx).padding_grip || r.fill == crate::handles::PINK.gamma_multiply(0.3),
                    _ => false,
                };
                pink && s.visual_bounding_rect().center().distance(at) < 0.6
            })
        };
        let shown = app.canvas.tex_doc.clone().unwrap();
        assert!(handle_at(&still, before), "{what}: the pressed handle shows");
        assert!(selection_drawn(&app, &still, &shown), "{what}");
        let check = |app: &FigApp, shapes: &[egui::Shape]| {
            assert!(!Arc::ptr_eq(&shown, &app.session.ds().unwrap().doc), "{what}: the drag edits the document");
            assert!(selection_drawn(app, shapes, &shown), "{what}: the outlines stay on the layers shown");
            assert!(!handle_at(shapes, after), "{what}: the handle is not ahead of the layers");
            assert!(Arc::ptr_eq(super::displayed_handle_doc(app).unwrap(), &shown), "{what}");
        };
        let moved = handle_pass(&mut app, &ctx, to, None);
        check(&app, &moved);
        assert!(handle_at(&moved, before), "{what}: the dragged handle stays on the layers shown");
        let released = handle_pass(&mut app, &ctx, to, Some(false));
        assert!(app.session.ds().unwrap().interaction.is_none(), "{what}: the release ends the drag");
        check(&app, &released);
        let waiting = handle_pass(&mut app, &ctx, to, None);
        check(&app, &waiting);
        present(&mut app);
        assert!(super::displayed_handle_doc(&app).is_none(), "{what}: the pixels caught up");
        let caught_up = handle_pass(&mut app, &ctx, to, None);
        let live = app.session.doc().unwrap().clone();
        assert!(selection_drawn(&app, &caught_up, &live), "{what}");
    }
}

/// The crop handles too: a drag on the image in crop mode moves them with the picture shown, not
/// ahead of it (#4282).
#[test]
fn a_crop_drag_draws_its_handles_over_the_presented_frame() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (crate::layers_drag_tests::Ui { mut app, .. }, _, _) = crate::crop_image_tests::setup();
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    app.run("image.crop", json!({}));
    let present = |app: &mut FigApp| {
        let ds = app.session.ds().unwrap();
        let image = render_now(&job(&ds.doc, ds.page, ds.uid, view_at((100.0, 50.0), 1.0, 400, 200))).unwrap();
        app.canvas.take_render(&ctx, image, egui::TextureOptions::LINEAR);
    };
    // The handle on the image's top left corner, `x` page units from the layer's.
    let handle_at = |app: &FigApp, shapes: &[egui::Shape], x: f64| {
        let at = app.to_screen(x, 0.0);
        let small = |r: Rect| r.center().distance(at) < 0.1 && r.width() == 8.0 && r.height() == 8.0;
        shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if small(r.rect) && r.fill == Color32::WHITE))
    };
    present(&mut app);
    let zoom = app.session.ds().unwrap().view.zoom;
    let from = app.to_screen(100.0, 50.0);
    let to = from + vec2((30.0 * zoom) as f32, 0.0);
    handle_pass(&mut app, &ctx, from, None);
    let pressed = handle_pass(&mut app, &ctx, from, Some(true));
    assert!(handle_at(&app, &pressed, 0.0));
    for button in [None, Some(false), None] {
        let shapes = handle_pass(&mut app, &ctx, to, button);
        assert!(handle_at(&app, &shapes, 0.0) && !handle_at(&app, &shapes, 30.0), "the handles wait for the picture");
    }
    present(&mut app);
    let shapes = handle_pass(&mut app, &ctx, to, None);
    assert!(handle_at(&app, &shapes, 30.0) && !handle_at(&app, &shapes, 0.0), "the picture arrived with its handles");
}

/// A handle pressed again before the pixels of its last drag arrive goes on from the values as
/// edited: holding it still changes nothing, and moving it a little changes a little (#4282).
#[test]
fn a_handle_pressed_again_before_the_pixels_goes_on_from_the_edited_values() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let present = |app: &mut FigApp, ctx: &Context| {
        let ds = app.session.ds().unwrap();
        let image = render_now(&job(&ds.doc, ds.page, ds.uid, view_at((100.0, 50.0), 1.0, 400, 200))).unwrap();
        app.canvas.take_render(ctx, image, egui::TextureOptions::LINEAR);
    };
    let drag = |app: &mut FigApp, ctx: &Context, from: egui::Pos2, by: f32| {
        handle_pass(app, ctx, from, None);
        handle_pass(app, ctx, from, Some(true));
        handle_pass(app, ctx, from + vec2(by, 0.0), None);
        handle_pass(app, ctx, from + vec2(by, 0.0), Some(false));
    };

    // An auto layout gap dragged to nothing, which leaves no band in the edited document.
    let (mut app, ctx, ids) = setup();
    let auto = json!({"layout": "horizontal", "padding": 20, "gap": 10});
    let frame = id(app.session.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 90, "props": auto})).unwrap());
    app.session.execute("node.reparent", &json!({"ids": ids[..2], "parent": frame})).unwrap();
    app.session.execute("select.set", &json!({"ids": [frame]})).unwrap();
    present(&mut app, &ctx);
    let gap = |app: &FigApp| app.session.doc().unwrap().node(frame).unwrap().layout.as_ref().unwrap().gap;
    let zoom = app.session.ds().unwrap().view.zoom as f32;
    let at = app.to_screen(75.0, 45.0);
    drag(&mut app, &ctx, at, -10.0 * zoom);
    assert_eq!(gap(&app), 0.0);
    drag(&mut app, &ctx, at, 0.0);
    assert_eq!(gap(&app), 0.0, "held still");
    drag(&mut app, &ctx, at, 4.0 * zoom);
    assert_eq!(gap(&app), 4.0);

    // A reorder: a small move of the ring where it shows doesn't take the layer back.
    let (mut app, ctx, ids) = setup();
    present(&mut app, &ctx);
    let x = |app: &FigApp| app.session.doc().unwrap().world_bounds(ids[0]).unwrap().x0;
    let (at, to) = (app.to_screen(25.0, 25.0), app.to_screen(105.0, 25.0));
    drag(&mut app, &ctx, at, to.x - at.x);
    let moved = x(&app);
    assert!(moved > 50.0);
    drag(&mut app, &ctx, at, 4.0);
    assert_eq!(x(&app), moved);

    // A crop's corner, after the image moved in its layer.
    let (crate::layers_drag_tests::Ui { mut app, .. }, layer, _) = crate::crop_image_tests::setup();
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    app.run("image.crop", json!({}));
    present(&mut app, &ctx);
    let crop = |app: &FigApp| format!("{:?}", app.session.doc().unwrap().node(layer).unwrap().fills);
    let zoom = app.session.ds().unwrap().view.zoom as f32;
    let middle = app.to_screen(100.0, 50.0);
    // Shown away from the layer's own corner, whose resize handle would take the press.
    handle_pass(&mut app, &ctx, middle, None);
    handle_pass(&mut app, &ctx, middle, Some(true));
    handle_pass(&mut app, &ctx, middle + vec2(30.0, 20.0) * zoom, None);
    handle_pass(&mut app, &ctx, middle + vec2(30.0, 20.0) * zoom, Some(false));
    present(&mut app, &ctx);
    drag(&mut app, &ctx, middle, 30.0 * zoom);
    let moved = crop(&app);
    let corner = app.to_screen(30.0, 20.0);
    handle_pass(&mut app, &ctx, corner, None);
    handle_pass(&mut app, &ctx, corner, Some(true));
    assert!(crate::handles::layout_or_crop_dragging(&ctx), "the crop's corner is pressed");
    handle_pass(&mut app, &ctx, corner + vec2(0.01, 0.0), None);
    handle_pass(&mut app, &ctx, corner, None);
    handle_pass(&mut app, &ctx, corner, Some(false));
    let close = |a: &str, b: &str| {
        let numbers =
            |s: &str| s.split(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-'))).filter_map(|n| n.parse::<f64>().ok()).collect::<Vec<_>>();
        let (a, b) = (numbers(a), numbers(b));
        a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-3)
    };
    assert!(close(&crop(&app), &moved), "held still: {} from {moved}", crop(&app));
}

/// Escape during a drag whose pixels are still being made: they arrive after the document went
/// back, and the handles stay on them until the pixels of the document as restored do (#4282).
#[test]
fn pixels_of_a_cancelled_drag_that_arrive_late_keep_their_handles() {
    use super::zoom_preview_tests::{job, view_at};
    use crate::render_worker::render_now;

    let (mut app, ctx, _) = setup();
    let pixels = |app: &FigApp| {
        let ds = app.session.ds().unwrap();
        render_now(&job(&ds.doc, ds.page, ds.uid, view_at((100.0, 50.0), 1.0, 400, 200))).unwrap()
    };
    let first = pixels(&app);
    app.canvas.take_render(&ctx, first, egui::TextureOptions::LINEAR);
    let (from, to) = (app.to_screen(65.0, 25.0), app.to_screen(85.0, 25.0));
    handle_pass(&mut app, &ctx, from, None);
    handle_pass(&mut app, &ctx, from, Some(true));
    handle_pass(&mut app, &ctx, to, None);
    let (late, dragged) = (pixels(&app), app.session.ds().unwrap().doc.clone());
    crate::selection_spacing::cancel(&mut app, &ctx);
    handle_pass(&mut app, &ctx, to, Some(false));
    app.canvas.take_render(&ctx, late, egui::TextureOptions::LINEAR);
    assert!(Arc::ptr_eq(super::displayed_handle_doc(&app).unwrap(), &dragged));
    let last = pixels(&app);
    app.canvas.take_render(&ctx, last, egui::TextureOptions::LINEAR);
    assert!(super::displayed_handle_doc(&app).is_none());
}

/// Makes the canvas's pixels those of the document as it is.
fn present(app: &mut FigApp, ctx: &Context) {
    use super::zoom_preview_tests::{job, view_at};
    let ds = app.session.ds().unwrap();
    let image = crate::render_worker::render_now(&job(&ds.doc, ds.page, ds.uid, view_at((100.0, 50.0), 1.0, 400, 200))).unwrap();
    app.canvas.take_render(ctx, image, egui::TextureOptions::LINEAR);
}

/// Presses at `from`, holds still for a pass, moves by `by` when there is a move, and lets go.
fn press_and_drag(app: &mut FigApp, ctx: &Context, from: egui::Pos2, by: egui::Vec2) {
    handle_pass(app, ctx, from, None);
    handle_pass(app, ctx, from, Some(true));
    handle_pass(app, ctx, from, None);
    if by != egui::Vec2::ZERO {
        handle_pass(app, ctx, from + by, None);
    }
    handle_pass(app, ctx, from + by, Some(false));
}

/// A frame of the first layers, `widths` wide, with an auto gap; it wraps when they don't fit.
fn auto_gap_frame(app: &mut FigApp, ids: &[NodeId], widths: &[u32], width: u32) -> NodeId {
    for (id, width) in ids.iter().zip(widths) {
        app.session.execute("node.set", &json!({"id": id, "props": {"width": width}})).unwrap();
    }
    let props = json!({"layout": "horizontal", "padding": 20, "gap": 0, "wrap": true, "mainAlign": "spaceBetween"});
    let frame = id(app.session.execute("frame.create", &json!({"x": 0, "y": 0, "width": width, "height": 160, "props": props})).unwrap());
    app.session.execute("node.reparent", &json!({"ids": ids[..widths.len()], "parent": frame})).unwrap();
    app.session.execute("select.set", &json!({"ids": [frame]})).unwrap();
    frame
}

/// Items that wrapped anew under a padding drag have as many gaps as before, but other ones: a gap
/// still shown between two layers no longer side by side goes on from the distance it shows, not
/// from that of the gap now in its place (#4282).
#[test]
fn a_gap_pressed_before_the_pixels_of_a_wrap_keeps_its_own_distance() {
    let (mut app, ctx, ids) = setup();
    let frame = auto_gap_frame(&mut app, &ids, &[50, 50, 50, 60], 230);
    present(&mut app, &ctx);
    let zoom = app.session.ds().unwrap().view.zoom as f32;
    let x = |app: &FigApp, i: usize| app.session.doc().unwrap().world_bounds(ids[i]).unwrap();
    // Three in the first line, 20 apart; the right padding then leaves room for two a line.
    assert_eq!((x(&app, 2).x0 - x(&app, 1).x1, x(&app, 3).y0 > x(&app, 2).y0), (20.0, true));
    let between = app.to_screen(x(&app, 1).x1 + 10.0, x(&app, 1).y0 + 25.0);
    let padding = app.to_screen(220.0, 80.0);
    press_and_drag(&mut app, &ctx, padding, vec2(-45.0 * zoom, 0.0));
    assert_eq!((x(&app, 1).x0 - x(&app, 0).x1, x(&app, 3).x0 - x(&app, 2).x1), (45.0, 35.0));
    press_and_drag(&mut app, &ctx, between, vec2(4.0 * zoom, 0.0));
    let gap = app.session.doc().unwrap().node(frame).unwrap().layout.as_ref().unwrap().gap;
    assert_eq!(gap, 24.0, "from the 20 shown");
}

/// A gap or padding handle pressed, held still and let go changes nothing: an auto gap stays auto,
/// and values between whole pixels stay as they are.
#[test]
fn a_layout_handle_held_still_changes_nothing() {
    let (mut app, ctx, ids) = setup();
    let frame = auto_gap_frame(&mut app, &ids, &[50, 50], 200);
    app.session.execute("node.set", &json!({"id": frame, "props": {"paddingLeft": 20.4}})).unwrap();
    present(&mut app, &ctx);
    let layout = |app: &FigApp| app.session.doc().unwrap().node(frame).unwrap().layout.clone().unwrap();
    let before = layout(&app);
    assert!(before.main_align.is_auto_gap());
    for (what, at) in [("Gap", (100.0, 45.0)), ("Padding", (10.0, 80.0))] {
        let at = app.to_screen(at.0, at.1);
        handle_pass(&mut app, &ctx, at, None);
        handle_pass(&mut app, &ctx, at, Some(true));
        assert_eq!(app.session.ds().unwrap().interaction.as_ref().map(|i| i.label.as_str()), Some(what));
        handle_pass(&mut app, &ctx, at, None);
        handle_pass(&mut app, &ctx, at, Some(false));
        assert_eq!(layout(&app), before, "{what}");
    }
    // Moved away and back, the drag did change it: the gap is fixed at the distance it had.
    let at = app.to_screen(100.0, 45.0);
    handle_pass(&mut app, &ctx, at, Some(true));
    handle_pass(&mut app, &ctx, at + vec2(9.0, 0.0), None);
    handle_pass(&mut app, &ctx, at, None);
    handle_pass(&mut app, &ctx, at, Some(false));
    assert!(!layout(&app).main_align.is_auto_gap());
    assert_eq!(layout(&app).gap, 60.0);
}

/// A ring pressed again before its pixels goes where it is let go: to the place in the row of the
/// ring shown there, or nowhere when it is back about its own; that place as shown is outlined
/// (#4282).
#[test]
fn a_ring_pressed_again_before_the_pixels_drops_under_the_pointer() {
    // The layers' widths, 30 apart; the first drag, between rings; the stops of the second layer's
    // ring in the drag after it; and the order that makes.
    let same = [50, 50, 50];
    let wide = [200, 50, 50];
    for (widths, (first, onto), stops, order) in [
        (same, (25.0, 105.0), &[185.0][..], [0, 2, 1]),
        (same, (25.0, 105.0), &[25.0], [1, 0, 2]),
        (same, (25.0, 105.0), &[109.0], [1, 0, 2]),
        (same, (25.0, 105.0), &[140.0], [1, 0, 2]),
        (same, (25.0, 105.0), &[185.0, 105.0], [1, 0, 2]),
        // The first layer is moved last: the second is first by now, and stays so or goes last.
        (wide, (100.0, 335.0), &[100.0], [1, 2, 0]),
        (wide, (100.0, 335.0), &[335.0], [2, 0, 1]),
        // The last layer is moved first: the second takes that place, or stays last.
        (wide, (335.0, 100.0), &[100.0], [1, 2, 0]),
        (wide, (335.0, 100.0), &[335.0], [2, 0, 1]),
    ] {
        let (mut app, ctx, ids) = setup();
        let mut x = 0;
        for (id, width) in ids.iter().zip(widths) {
            app.session.execute("node.set", &json!({"id": id, "props": {"x": x, "width": width}})).unwrap();
            x += width + 30;
        }
        present(&mut app, &ctx);
        let at = |app: &FigApp, x: f64| app.to_screen(x, 25.0);
        let (from, to) = (at(&app, first), at(&app, onto));
        press_and_drag(&mut app, &ctx, from, to - from);
        let ring = at(&app, f64::from(widths[0]) + 55.0);
        handle_pass(&mut app, &ctx, ring, None);
        handle_pass(&mut app, &ctx, ring, Some(true));
        assert!(crate::selection_spacing::dragging(&ctx));
        let stops: Vec<_> = stops.iter().map(|x| at(&app, *x)).collect();
        let mut shown = vec![];
        for (width, x) in widths.iter().zip([0, widths[0] + 30, widths[0] + widths[1] + 60]) {
            shown.push(Rect::from_two_pos(app.to_screen(f64::from(x), 0.0), app.to_screen(f64::from(x + width), 50.0)));
        }
        for stop in &stops {
            let shapes = handle_pass(&mut app, &ctx, *stop, None);
            let place = shown.iter().find(|r| r.contains(*stop)).or_else(|| shown.iter().min_by_key(|r| r.center().distance(*stop) as i32));
            let outlined: Vec<_> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Rect(r) if r.stroke.width == 2.0 && r.stroke_kind == egui::StrokeKind::Outside => Some(r.rect.shrink(3.0)),
                    _ => None,
                })
                .collect();
            let near = |r: &Rect| place.is_some_and(|p| (r.min - p.min).length() < 0.1 && (r.max - p.max).length() < 0.1);
            assert!(outlined.len() == 1 && outlined.iter().all(near), "{widths:?} at {stop:?}: {outlined:?} outlined, not {place:?}");
        }
        handle_pass(&mut app, &ctx, stops[stops.len() - 1], Some(false));
        let x = |i: usize| app.session.doc().unwrap().world_bounds(ids[i]).unwrap().x0;
        let mut now = [0, 1, 2];
        now.sort_by(|a, b| x(*a).total_cmp(&x(*b)));
        assert_eq!(now, order, "{widths:?}: {first} onto {onto}, then to {stops:?}");
    }
}

/// A spacing handle pressed before the pixels of layers moved to another row stays in the row where
/// it was pressed until they arrive (#4282).
#[test]
fn a_spacing_handle_pressed_before_the_pixels_stays_in_the_row_shown() {
    let (mut app, ctx, ids) = setup();
    present(&mut app, &ctx);
    for id in &ids[..3] {
        app.session.execute("node.set", &json!({"id": id, "props": {"y": 100}})).unwrap();
    }
    // As after a drag that took them there.
    app.canvas.pending_handle_drag = Arc::downgrade(&app.session.ds().unwrap().doc);
    let bar_at = |shapes: &[egui::Shape], at: egui::Pos2| {
        shapes.iter().any(|s| {
            matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == crate::handles::PINK && stroke.width == 3.0)
                && s.visual_bounding_rect().center().distance(at) < 0.6
        })
    };
    let (shown, edited) = (app.to_screen(65.0, 25.0), app.to_screen(65.0, 125.0));
    handle_pass(&mut app, &ctx, shown, None);
    handle_pass(&mut app, &ctx, shown, Some(true));
    let held = handle_pass(&mut app, &ctx, shown, None);
    assert!(crate::selection_spacing::dragging(&ctx));
    assert!(bar_at(&held, shown) && !bar_at(&held, edited), "in the row shown");
    present(&mut app, &ctx);
    let caught_up = handle_pass(&mut app, &ctx, shown, None);
    assert!(bar_at(&caught_up, edited) && !bar_at(&caught_up, shown), "with its layers once they show");
}

/// The image in crop mode is pressed where it shows while its layer, scaled, is ahead of the
/// pixels: inside it to move the crop, on a corner to go on from the crop as it is (#4282).
#[test]
fn a_crop_is_pressed_where_it_shows_while_its_layer_scales() {
    let (crate::layers_drag_tests::Ui { mut app, .. }, layer, _) = crate::crop_image_tests::setup();
    let ctx = Context::default();
    set_canvas_page(&ctx, Color32::WHITE);
    app.run("image.crop", json!({}));
    present(&mut app, &ctx);
    let zoom = app.session.ds().unwrap().view.zoom as f32;
    let crop = |app: &FigApp| match &app.session.doc().unwrap().node(layer).unwrap().fills[0].kind {
        figcraft_color::PaintKind::Image(img) => img.crop.map(figcraft_color::ImagePaint::crop_rect).unwrap(),
        _ => panic!("image fill"),
    };
    let close = |a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)| [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 1e-4);
    // The image's corner away from the layer's own, whose resize handle would take the press.
    let middle = app.to_screen(100.0, 50.0);
    press_and_drag(&mut app, &ctx, middle, vec2(30.0, 20.0) * zoom);
    assert!(close(crop(&app), (0.15, 0.2, 1.15, 1.2)), "{:?}", crop(&app));
    present(&mut app, &ctx);
    app.session.tool.tool = figcraft_engine::ToolId::Scale;
    app.session.execute("node.set", &json!({"id": layer, "props": {"width": 100, "height": 50}})).unwrap();
    assert!(!Arc::ptr_eq(super::displayed_handle_doc(&app).unwrap(), &app.session.ds().unwrap().doc));

    for corner in [(30.0, 20.0), (32.0, 21.0)] {
        let corner = app.to_screen(corner.0, corner.1);
        handle_pass(&mut app, &ctx, corner, None);
        handle_pass(&mut app, &ctx, corner, Some(true));
        assert!(crate::handles::layout_or_crop_dragging(&ctx), "the corner shown is pressed");
        assert!(!Arc::ptr_eq(super::displayed_handle_doc(&app).unwrap(), &app.session.ds().unwrap().doc), "the handles stay on the pixels");
        handle_pass(&mut app, &ctx, corner, None);
        handle_pass(&mut app, &ctx, corner, Some(false));
        assert!(close(crop(&app), (0.15, 0.2, 1.15, 1.2)), "held still: {:?}", crop(&app));
    }
    // Inside the image as shown, outside it as edited, and on the edited layer's own edge.
    for (at, x) in [((150.0, 75.0), 0.25), ((100.0, 40.0), 0.35)] {
        let at = app.to_screen(at.0, at.1);
        press_and_drag(&mut app, &ctx, at, vec2(10.0 * zoom, 0.0));
        assert!(app.ui.crop.is_some(), "still in crop mode");
        assert!(close(crop(&app), (x, 0.2, x + 1.0, 1.2)), "{:?}", crop(&app));
    }
}
