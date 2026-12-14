//! The Motion inspector's keyframed colours and effects, and the clip window opened by the
//! Animations "+" menu: edits write keyframes at the playhead (not the static fill / effect), and
//! the evaluated node carries the interpolated value the canvas draws.

use figcraft_color::Color;
use figcraft_doc::NodeId;
use figcraft_doc::anim::motion::{self, AnimProperty, AnimValue, ClipKind};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

fn setup() -> (Ui, NodeId) {
    let mut s = Session::new();
    let created = s.execute("node.create", &json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    let layer = NodeId(created["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [layer]})).unwrap();
    let mut u = Ui::new(s);
    crate::motion::set_open(&mut u.app, true);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    (u, layer)
}

fn track_len(u: &Ui, layer: NodeId, prop: AnimProperty) -> usize {
    u.app.session.doc().unwrap().node(layer).unwrap().motion.track(prop).map_or(0, |t| t.keys.len())
}

/// Fill edits in Motion mode key the colour at the playhead; the evaluated node interpolates it.
#[test]
fn fill_edits_write_keyframes_that_the_canvas_evaluates() {
    let (mut u, layer) = setup();
    let red = Color::from_rgb8_const(255, 0, 0);
    let blue = Color::from_rgb8_const(0, 0, 255);
    u.app.ui.motion.playhead_ms = 0.0;
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::FillColor, AnimValue::Color(red));
    u.app.ui.motion.playhead_ms = 1000.0;
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::FillColor, AnimValue::Color(blue));
    assert_eq!(track_len(&u, layer, AnimProperty::FillColor), 2, "two keyframes, not a static fill edit");

    let doc = u.app.session.doc().unwrap();
    let n = doc.node(layer).unwrap();
    let mid = motion::evaluate_node(n, 500.0).fill_color.expect("an evaluated fill colour");
    assert!((mid.r - 0.5).abs() < 0.02 && (mid.b - 0.5).abs() < 0.02, "half way: {mid:?}");
    let end = motion::evaluate_node(n, 1000.0).fill_color.expect("the end colour");
    assert!((end.b - 1.0).abs() < 0.02 && end.r.abs() < 0.02, "the second keyframe: {end:?}");
}

/// The first drop shadow's offset keys like the inspector's own fields, and the canvas sees it.
#[test]
fn shadow_edits_write_keyframes_for_the_first_drop_shadow() {
    let (mut u, layer) = setup();
    u.app.session.execute("effect.add", &json!({"ids": [layer], "type": "dropShadow"})).unwrap();
    u.app.ui.motion.playhead_ms = 0.0;
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::ShadowX, AnimValue::Scalar(0.0));
    u.app.ui.motion.playhead_ms = 1000.0;
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::ShadowX, AnimValue::Scalar(40.0));
    assert_eq!(track_len(&u, layer, AnimProperty::ShadowX), 2);

    let doc = u.app.session.doc().unwrap();
    let n = doc.node(layer).unwrap();
    let mid = motion::evaluate_node(n, 500.0).shadow_x.expect("an evaluated shadow x");
    assert!((mid - 20.0).abs() < 0.5, "half way: {mid}");
}

/// The "+" menu adds one clip of the chosen kind and opens its settings window, which stays open
/// across frames (the popover measures itself on the first one).
#[test]
fn the_plus_menu_adds_one_kind_and_opens_its_window() {
    let (mut u, layer) = setup();
    crate::motion::inspector::add_clip(&mut u.app, layer, ClipKind::Scale);
    let (clips, id) = {
        let doc = u.app.session.doc().unwrap();
        let clips = doc.node(layer).unwrap().motion.clips.clone();
        (clips.clone(), clips[0].id)
    };
    assert_eq!(clips.len(), 1, "one clip, not several");
    assert_eq!(clips[0].kind, ClipKind::Scale);
    assert_eq!(u.app.ui.motion.clip_popover, Some((layer, id)), "its settings open");
    for _ in 0..4 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.motion.clip_pop.is_some(), "the window is kept between frames");
    assert_eq!(u.app.ui.motion.clip_popover, Some((layer, id)), "and stays open");
}

/// The preview is a picture, not an edit: the evaluated page is handed to the renderer while the
/// session keeps the document itself, at its own values, for input, commands and undo.
#[test]
fn the_motion_preview_never_replaces_the_document() {
    let (mut u, layer) = setup();
    {
        // Two position keyframes, written through the model (the inspector's own path is the
        // `motion.keyframe` command, which the other tests cover).
        let ds = u.app.session.ds_mut().unwrap();
        let doc = std::sync::Arc::make_mut(&mut ds.doc);
        let pos = doc.node_mut(layer).unwrap().motion.ensure_track(AnimProperty::Position);
        pos.set_key(0, AnimValue::Vec2(figcraft_geom::Vec2::new(0.0, 0.0)), None);
        pos.set_key(1000, AnimValue::Vec2(figcraft_geom::Vec2::new(100.0, 100.0)), None);
    }
    u.app.ui.motion.playhead_ms = 500.0;
    let held = u.app.session.ds().unwrap().doc.clone();
    let steps = u.app.session.undo_labels(100).len();
    let preview = u.app.preview_document().expect("a preview at 500 ms");
    let x = |doc: &figcraft_doc::Document| doc.node(layer).unwrap().transform.as_coeffs()[4];
    assert!((x(&preview) - 50.0).abs() < 1e-6, "the preview shows the page half way: {}", x(&preview));
    assert_eq!(x(&held), 0.0, "the document keeps its own position");
    assert!(std::sync::Arc::ptr_eq(&held, &u.app.session.ds().unwrap().doc), "the session's document is the same one");
    assert_eq!(u.app.session.undo_labels(100).len(), steps, "and a preview is no undo step");
}

/// A document that refuses edits — a version preview, say — drops a Motion edit instead of writing
/// it: the keyframe and clip commands never run, so nothing reaches the file or its undo.
#[test]
fn a_refusing_document_drops_the_inspectors_edits() {
    let (mut u, layer) = setup();
    u.app.ui.motion.playhead_ms = 500.0;
    let doc = u.app.session.doc().unwrap().clone();
    let before = serde_json::to_string(&doc).unwrap();
    let steps = u.app.session.undo_labels(100).len();
    u.app.session.ds_mut().unwrap().start_preview("v1", "Version 1", 0, std::sync::Arc::new(doc));
    let red = Color::from_rgb8_const(255, 0, 0);
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::FillColor, AnimValue::Color(red));
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::Opacity, AnimValue::Scalar(0.5));
    crate::motion::inspector::add_clip(&mut u.app, layer, ClipKind::Opacity);
    assert_eq!(track_len(&u, layer, AnimProperty::FillColor), 0, "no colour key");
    assert_eq!(track_len(&u, layer, AnimProperty::Opacity), 0, "no opacity key");
    assert!(u.app.session.doc().unwrap().node(layer).unwrap().motion.clips.is_empty(), "no clip");
    assert_eq!(serde_json::to_string(u.app.session.doc().unwrap()).unwrap(), before, "the document is what it was");
    assert_eq!(u.app.session.undo_labels(100).len(), steps, "and no undo step");
}

/// Gives `layer` one fill: a linear gradient from opaque black to white at half alpha.
fn give_gradient(u: &mut Ui, layer: NodeId) {
    let paint = figcraft_color::Paint {
        kind: figcraft_color::PaintKind::Gradient(figcraft_color::Gradient {
            kind: figcraft_color::GradientKind::Linear,
            stops: vec![
                figcraft_color::ColorStop { position: 0.0, color: Color::BLACK },
                figcraft_color::ColorStop { position: 1.0, color: Color::new(1.0, 1.0, 1.0, 0.5) },
            ],
            from: (0.5, 0.0),
            to: (0.5, 1.0),
            width: (0.0, 0.0),
        }),
        ..figcraft_color::Paint::solid(Color::BLACK)
    };
    u.app.session.execute("fill.set", &json!({"ids": [layer], "index": 0, "paint": paint})).unwrap();
}

fn first_gradient(doc: &figcraft_doc::Document, layer: NodeId) -> figcraft_color::Gradient {
    let n = doc.node(layer).unwrap();
    match &n.fills[motion::first_gradient(&n.fills).expect("a gradient fill")].kind {
        figcraft_color::PaintKind::Gradient(g) => g.clone(),
        other => panic!("not a gradient: {other:?}"),
    }
}

/// The Gradient rows key the first gradient fill's stop colours, stop positions and handles at
/// the playhead; half way between two keys the canvas preview draws them half way.
#[test]
fn gradient_edits_write_keyframes_that_the_preview_draws_half_way() {
    let (mut u, layer) = setup();
    give_gradient(&mut u, layer);
    let red = Color::new(1.0, 0.0, 0.0, 1.0);
    let keys: [(AnimProperty, AnimValue, AnimValue); 5] = [
        (AnimProperty::GradientStopColor(0), AnimValue::Color(Color::BLACK), AnimValue::Color(red)),
        (AnimProperty::GradientStopColor(1), AnimValue::Color(Color::new(1.0, 1.0, 1.0, 0.5)), AnimValue::Color(Color::new(1.0, 1.0, 1.0, 1.0))),
        (AnimProperty::GradientStopPosition(0), AnimValue::Scalar(0.0), AnimValue::Scalar(0.5)),
        (AnimProperty::GradientStart, AnimValue::Vec2(figcraft_geom::Vec2::new(0.5, 0.0)), AnimValue::Vec2(figcraft_geom::Vec2::new(0.0, 0.5))),
        (AnimProperty::GradientEnd, AnimValue::Vec2(figcraft_geom::Vec2::new(0.5, 1.0)), AnimValue::Vec2(figcraft_geom::Vec2::new(1.0, 0.5))),
    ];
    let steps = u.app.session.undo_labels(100).len();
    for (prop, from, to) in keys {
        u.app.ui.motion.playhead_ms = 0.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, prop, from);
        u.app.ui.motion.playhead_ms = 1000.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, prop, to);
        assert_eq!(track_len(&u, layer, prop), 2, "{prop:?}: two keyframes");
    }
    assert_eq!(u.app.session.undo_labels(100).len(), steps + 10, "each edit is one undo step");

    u.app.ui.motion.playhead_ms = 500.0;
    let preview = u.app.preview_document().expect("a preview at 500 ms");
    let g = first_gradient(&preview, layer);
    assert!((g.stops[0].color.r - 0.5).abs() < 0.01 && g.stops[0].color.g.abs() < 0.01, "stop 1 half way to red: {:?}", g.stops[0].color);
    assert!((g.stops[1].color.a - 0.75).abs() < 0.01, "stop 2's alpha half way: {:?}", g.stops[1].color);
    assert!((g.stops[0].position - 0.25).abs() < 1e-4, "stop 1 half way along: {}", g.stops[0].position);
    assert!((g.from.0 - 0.25).abs() < 1e-9 && (g.from.1 - 0.25).abs() < 1e-9, "start half way: {:?}", g.from);
    assert!((g.to.0 - 0.75).abs() < 1e-9 && (g.to.1 - 0.75).abs() < 1e-9, "end half way: {:?}", g.to);
    let held = first_gradient(u.app.session.doc().unwrap(), layer);
    assert_eq!((held.stops[0].color, held.from), (Color::BLACK, (0.5, 0.0)), "the document keeps its own gradient");

    // The Motion panel draws with the gradient keyed, Gradient rows and all.
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

/// A layer without a gradient fill can't take a gradient track: the command refuses it and
/// nothing is written, the way a missing stop is refused on a gradient.
#[test]
fn a_layer_without_a_gradient_refuses_gradient_keys() {
    let (mut u, layer) = setup();
    let steps = u.app.session.undo_labels(100).len();
    u.app.ui.motion.playhead_ms = 0.0;
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::GradientStopColor(0), AnimValue::Color(Color::BLACK));
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::GradientStart, AnimValue::Vec2(figcraft_geom::Vec2::ZERO));
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStopColor(0)), 0, "no stop key");
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStart), 0, "no handle key");
    assert_eq!(u.app.session.undo_labels(100).len(), steps, "and no undo step");
    let err =
        u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "property": "Stop 1 color", "time": 0, "value": {"Color": "#FF0000"}}));
    assert!(err.is_err(), "the command says why: {err:?}");

    give_gradient(&mut u, layer);
    let third =
        u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "property": "Stop 3 position", "time": 0, "value": {"Scalar": 0.5}}));
    assert!(third.is_err(), "a two-stop gradient has no third stop: {third:?}");
    let first = u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "property": "stop 1 position", "time": 0}));
    assert_eq!(first.expect("the first stop keys")["added"], 1);
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStopPosition(0)), 1);
}

/// A document that refuses edits drops gradient keys like any other.
#[test]
fn a_refusing_document_drops_gradient_keys() {
    let (mut u, layer) = setup();
    give_gradient(&mut u, layer);
    let doc = u.app.session.doc().unwrap().clone();
    let steps = u.app.session.undo_labels(100).len();
    u.app.session.ds_mut().unwrap().start_preview("v1", "Version 1", 0, std::sync::Arc::new(doc));
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::GradientStopColor(1), AnimValue::Color(Color::BLACK));
    crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::GradientEnd, AnimValue::Vec2(figcraft_geom::Vec2::ZERO));
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStopColor(1)), 0);
    assert_eq!(track_len(&u, layer, AnimProperty::GradientEnd), 0);
    assert_eq!(u.app.session.undo_labels(100).len(), steps, "no undo step");
}

/// Keying every track (`all`, the timeline's "+") skips a gradient track the layer can no longer
/// take: its stop or its whole gradient fill was removed after it was keyed.
#[test]
fn keying_every_track_skips_a_gradient_the_layer_lost() {
    let (mut u, layer) = setup();
    give_gradient(&mut u, layer);
    for property in ["Stop 2 color", "Gradient start", "Opacity"] {
        u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "property": property, "time": 0})).unwrap();
    }
    // The second stop goes: the gradient stays, with one stop.
    let mut one_stop = first_gradient(u.app.session.doc().unwrap(), layer);
    one_stop.stops.truncate(1);
    let paint = figcraft_color::Paint { kind: figcraft_color::PaintKind::Gradient(one_stop), ..figcraft_color::Paint::solid(Color::BLACK) };
    u.app.session.execute("fill.set", &json!({"ids": [layer], "index": 0, "paint": paint})).unwrap();
    let added = u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "all": true, "time": 500})).unwrap();
    assert_eq!(added["added"], 2, "the start handle and opacity, not the missing stop: {added}");
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStopColor(1)), 1, "no key for the stop that went");
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStart), 2);

    // The gradient fill goes: only opacity keys.
    u.app.session.execute("fill.set", &json!({"ids": [layer], "index": 0, "color": "#FF0000"})).unwrap();
    let added = u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "all": true, "time": 900})).unwrap();
    assert_eq!(added["added"], 1, "opacity only: {added}");
    assert_eq!(track_len(&u, layer, AnimProperty::GradientStart), 2, "no key for a gradient the layer lost");
    assert_eq!(track_len(&u, layer, AnimProperty::Opacity), 3);
    // With a value, too: the lost gradient's tracks neither take it nor refuse it.
    let added = u.app.session.execute("motion.keyframe", &json!({"ids": [layer], "all": true, "time": 1200, "value": {"Scalar": 0.5}}));
    assert_eq!(added.expect("opacity takes a number")["added"], 1);
}

/// While Motion is open, a code shader on the page reads the playhead as its `time`; closed, or
/// for a page whose shaders don't read it, the canvas draws them still.
#[test]
fn the_motion_preview_plays_shaders_reading_time_and_the_canvas_holds_them_still() {
    let (mut u, layer) = setup();
    let ctx = egui::Context::default();
    u.app.ui.motion.playhead_ms = 500.0;
    assert_eq!(u.app.motion_live(&ctx), figcraft_render::Live::default(), "no shader reads time");
    let shader = json!({"ids": [layer], "effect": {"type": "shader", "pattern": "code", "source": "fract(x + time)"}});
    u.app.session.execute("effect.add", &shader).unwrap();
    assert_eq!(u.app.motion_live(&ctx).time, 0.5, "the playhead, in seconds");
    crate::motion::set_open(&mut u.app, false);
    assert_eq!(u.app.motion_live(&ctx), figcraft_render::Live::default(), "the editing canvas draws it still");
}

/// With enhanced contrast in either theme, the timeline's draggable parts (the layer's span, a
/// clip's bar, the keyframe diamonds) are outlined 3:1 apart from every row they sit on, resting or
/// selected, and its editable time fields are edged 3:1 apart from the panel.
#[test]
fn timeline_bars_keys_and_fields_stand_out_with_enhanced_contrast() {
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    for theme in ["view.themeLight", "view.themeDark"] {
        let (mut u, layer) = setup();
        u.app.session.execute(theme, &json!({})).unwrap();
        u.app.session.prefs.enhanced_contrast = true;
        u.app.ui.motion.playhead_ms = 0.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::Opacity, AnimValue::Scalar(1.0));
        u.app.ui.motion.playhead_ms = 1000.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::Opacity, AnimValue::Scalar(0.0));
        crate::motion::inspector::add_clip(&mut u.app, layer, ClipKind::Scale);
        u.app.ui.motion.clip_popover = None;
        u.frame(vec![]);
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let t = crate::theme::Tokens::get(&u.ctx);
        assert!(t.contrast);
        let bars: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(x) if (x.rect.height() - 22.0).abs() < 0.5 && x.stroke.width > 0.0 => Some(x.stroke.color),
                _ => None,
            })
            .collect();
        assert!(bars.len() >= 2, "{theme}: the layer's span and the clip are outlined: {bars:?}");
        let keys: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                // Diamonds only: small four-point shapes (the canvas's selection outline has four
                // points too).
                egui::Shape::Path(p) if p.points.len() == 4 && p.stroke.width > 0.0 && egui::Rect::from_points(&p.points).width() < 14.0 => {
                    match p.stroke.color {
                        egui::epaint::ColorMode::Solid(col) => Some(col),
                        _ => None,
                    }
                }
                _ => None,
            })
            .collect();
        assert!(keys.len() >= 2, "{theme}: the keyframes are painted");
        for (what, col) in bars.iter().map(|b| ("a bar's outline", *b)).chain(keys.iter().map(|k| ("a keyframe's outline", *k))) {
            for bg in [t.panel, t.selected_row, t.selected_row_child] {
                let ratio = c(bg.blend(col)).contrast(c(bg));
                assert!(ratio >= 3.0, "{theme}: {what} {col:?} on the row {bg:?} is {ratio:.2}:1");
            }
        }
        let fields: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(x) if x.fill == t.field && x.rect.height() < 24.0 => Some(x.rect),
                _ => None,
            })
            .collect();
        let edged: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(x) if fields.contains(&x.rect) && x.fill == egui::Color32::TRANSPARENT && x.stroke.width > 0.0 => {
                    Some(x.stroke.color)
                }
                _ => None,
            })
            .collect();
        assert!(edged.len() >= 2, "{theme}: the current time and the duration are edged");
        for col in edged {
            let ratio = c(col).contrast(c(t.panel));
            assert!(ratio >= 3.0, "{theme}: a time field's edge {col:?} on the panel is {ratio:.2}:1");
        }
    }
}

/// With enhanced contrast the playhead, the easing link between two keys (before and after it is
/// selected) and the keys of a hidden track all stand out at 3:1 from the panel and the row tints.
#[test]
fn playhead_links_and_hidden_keys_stand_out_with_enhanced_contrast() {
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    let stroke = |m: &egui::epaint::ColorMode| match m {
        egui::epaint::ColorMode::Solid(col) => Some(*col),
        _ => None,
    };
    for theme in ["view.themeLight", "view.themeDark"] {
        let (mut u, layer) = setup();
        u.app.session.execute(theme, &json!({})).unwrap();
        u.app.session.prefs.enhanced_contrast = true;
        u.app.ui.motion.playhead_ms = 0.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::Opacity, AnimValue::Scalar(1.0));
        u.app.ui.motion.playhead_ms = 1000.0;
        crate::motion::inspector::commit_anim_value(&mut u.app, layer, AnimProperty::Opacity, AnimValue::Scalar(0.0));
        u.app.ui.motion.playhead_ms = 500.0;
        u.app.session.doc_mut().unwrap().get_mut(layer).unwrap().motion.track_mut(AnimProperty::Opacity).unwrap().visible = false;
        let paint = |u: &mut Ui| {
            u.frame(vec![]);
            crate::live_tests::flat(&u.frame_output(vec![]).shapes)
        };
        let check = |theme: &str, what: &str, col: egui::Color32, t: &crate::theme::Tokens| {
            // Composite the (possibly translucent) colour over the row, as it is shown.
            for bg in [t.panel, t.selected_row, t.selected_row_child] {
                let ratio = c(bg.blend(col)).contrast(c(bg));
                assert!(ratio >= 3.0, "{theme}: {what} {col:?} on {bg:?} is {ratio:.2}:1");
            }
        };
        let shapes = paint(&mut u);
        let t = crate::theme::Tokens::get(&u.ctx);
        assert!(t.contrast);
        // The hidden track's diamonds: small four-point outlines.
        let keys: Vec<(egui::Pos2, egui::Color32)> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Path(p) if p.points.len() == 4 && p.stroke.width > 0.0 && egui::Rect::from_points(&p.points).width() < 14.0 => {
                    stroke(&p.stroke.color).map(|col| (egui::Rect::from_points(&p.points).center(), col))
                }
                _ => None,
            })
            .collect();
        assert!(keys.len() >= 2, "{theme}: the hidden track's keys are painted");
        for (_, col) in &keys {
            check(theme, "a hidden track's key", *col, &t);
        }
        // The playhead: its round head, and the line from its centre down.
        let head = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Circle(x) if (x.radius - 5.5).abs() < 0.1 => Some((x.center, x.fill)),
                _ => None,
            })
            .expect("the playhead's head is painted");
        check(theme, "the playhead's head", head.1, &t);
        // Every stroke down the playhead's x, in paint order: the last is the line itself.
        let down: Vec<(usize, egui::Stroke)> = shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                egui::Shape::LineSegment { points, stroke } if points[0].x == head.0.x && points[1].x == head.0.x && points[1].y > head.0.y => {
                    Some((i, *stroke))
                }
                _ => None,
            })
            .collect();
        let &(line_at, line) = down.last().expect("the playhead's line is painted");
        check(theme, "the playhead's line", line.color, &t);
        // It crosses the layer's animation span, a translucent accent bar: whatever sits right
        // under the line there must be a halo it stands out from, painted over the bar.
        let spans: Vec<usize> = shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                egui::Shape::Rect(x)
                    if (x.rect.height() - 22.0).abs() < 0.5 && x.fill.a() > 0 && x.rect.left() < head.0.x && x.rect.right() > head.0.x =>
                {
                    Some(i)
                }
                _ => None,
            })
            .collect();
        assert!(!spans.is_empty(), "{theme}: the playhead crosses the animation span");
        let (_, halo) = down
            .iter()
            .rev()
            .skip(1)
            .find(|(i, h)| *i > *spans.iter().max().unwrap() && *i < line_at && h.width >= line.width + 2.0)
            .copied()
            .expect("a halo under the playhead covers the span");
        assert_eq!(halo.color.a(), 255, "{theme}: the halo is opaque");
        let ratio = c(halo.color.blend(line.color)).contrast(c(halo.color));
        assert!(ratio >= 3.0, "{theme}: the playhead on its halo is {ratio:.2}:1");
        // The link between two keys of one row: it runs from one diamond's tip to the next's, the
        // same short way in from each centre.
        let centres: Vec<egui::Pos2> = keys.iter().map(|k| k.0).collect();
        let link = |shapes: &[egui::Shape]| {
            shapes.iter().find_map(|s| match s {
                egui::Shape::LineSegment { points, stroke } => {
                    let [a, b] = *points;
                    let ends = centres.iter().filter(|k| (k.y - a.y).abs() < 0.5 && (b.y - a.y).abs() < 0.5);
                    let starts = ends.clone().any(|k| a.x - k.x > 0.0 && a.x - k.x < 14.0);
                    let stops = ends.clone().any(|k| k.x - b.x > 0.0 && k.x - b.x < 14.0);
                    (starts && stops).then_some((*stroke, a.y))
                }
                _ => None,
            })
        };
        let (rest, cy) = link(&shapes).expect("the easing link is painted before it is selected");
        check(theme, "a resting easing link", rest.color, &t);
        u.app.ui.motion.selection.insert(crate::motion::SelItem::Segment(layer, AnimProperty::Opacity, 0));
        let shapes = paint(&mut u);
        let (chosen, _) = link(&shapes).expect("the selected easing link is painted");
        check(theme, "a selected easing link", chosen.color, &t);
        assert!(chosen.width > rest.width, "{theme}: the selected link is heavier than a resting one");
        let badge: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(x) if (x.rect.width() - 16.0).abs() < 0.5 && (x.rect.center().y - cy).abs() < 0.5 && x.stroke.width > 0.0 => {
                    Some(x.stroke.color)
                }
                _ => None,
            })
            .collect();
        assert!(!badge.is_empty(), "{theme}: the selected link's easing badge is outlined");
        for col in badge {
            check(theme, "the easing badge's outline", col, &t);
        }
    }
}
