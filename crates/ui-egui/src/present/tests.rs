use super::*;
use figcraft_doc::NodeKind;

use crate::present_tests::{Ui, id};

#[test]
fn device_picker_reflows_without_resizing_the_saved_frame_and_can_revert() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 894, "height": 844})).unwrap());
    let right =
        id(&session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 804, "y": 20, "width": 80, "height": 40})).unwrap());
    session.execute("node.set", &json!({"id": right, "props": {"constraints": {"horizontal": "right", "vertical": "top"}}})).unwrap();
    let mut ui = Ui::new(session);
    ui.run("proto.present", json!({"start": frame}));

    let mut presenter = ui.app.ui.present.take().unwrap();
    presenter.pan = Some((100.0, 200.0));
    presenter.scroll.insert(frame, (75.0, 50.0));
    choose_device(&mut ui.app, &mut presenter, "iPhone 17");
    assert!(presenter.pan.is_none() && presenter.scroll.is_empty());
    ui.app.ui.present = Some(presenter);
    ui.frame(vec![]);

    let shown = &ui.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap();
    assert_eq!((shown.node(frame).unwrap().width, shown.node(frame).unwrap().height), (402.0, 874.0));
    assert_eq!(shown.world_bounds(right).unwrap().x0, 312.0, "right constraint follows the phone edge");
    assert_eq!(ui.app.inspect()["presenter"]["viewport"], json!([402.0, 874.0]));
    assert_eq!(ui.app.inspect()["presenter"]["scrollRange"], json!([0.0, 0.0]));
    assert_eq!(ui.app.session.doc().unwrap().node(frame).unwrap().width, 894.0, "the saved design keeps its geometry");

    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1440.0, 900.0));
    let screen_before = layout(ui.app.ui.present.as_mut().unwrap(), area, FULL, 1.0).unwrap().screen;
    ui.button(pos2(720.0, 440.0), true);
    ui.frame(vec![egui::Event::PointerMoved(pos2(300.0, 300.0))]);
    ui.button(pos2(300.0, 300.0), false);
    assert_eq!(ui.app.inspect()["presenter"]["scroll"], json!([0.0, 0.0]), "fitted content does not move");
    assert_eq!(layout(ui.app.ui.present.as_mut().unwrap(), area, FULL, 1.0).unwrap().screen, screen_before);

    let mut presenter = ui.app.ui.present.take().unwrap();
    choose_device(&mut ui.app, &mut presenter, "None");
    ui.app.ui.present = Some(presenter);
    ui.frame(vec![]);
    assert_eq!(ui.app.inspect()["presenter"]["frameSize"], json!([894.0, 844.0]));
    assert_eq!(ui.app.inspect()["presenter"]["responsive"], Value::Null);
}

#[test]
fn device_presets_show_their_screen_at_the_real_resolution_in_their_body() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 894, "height": 844})).unwrap());
    let mut ui = Ui::new(session);
    ui.run("proto.present", json!({"start": frame}));
    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1440.0, 860.0));

    for (name, width, height) in
        [("iPad mini", 744.0, 1133.0), ("MacBook Air", 1280.0, 832.0), ("Desktop", 1440.0, 1024.0), ("iPhone 17", 402.0, 874.0)]
    {
        let mut presenter = ui.app.ui.present.take().unwrap();
        choose_device(&mut ui.app, &mut presenter, name);
        ui.app.ui.present = Some(presenter);
        ui.frame(vec![]);

        let presenter = ui.app.ui.present.as_mut().unwrap();
        let laid = layout(presenter, area, FULL, 1.0).unwrap();
        assert!(laid.color.is_some(), "{name}: drawn in its body");
        assert!((f64::from(laid.screen.width()) / laid.scale - width).abs() < 0.1, "{name}: width");
        assert!((f64::from(laid.screen.height()) / laid.scale - height).abs() < 0.1, "{name}: height");
        assert_eq!(ui.app.session.doc().unwrap().node(frame).unwrap().width, 894.0);
    }
}

/// A phone shows a frame's content past its screen only as far as the frame's overflow lets it
/// scroll: with "No scrolling" it's clipped, like on every other device.
#[test]
fn a_phone_scrolls_only_what_the_frames_overflow_allows() {
    let on_phone = |overflow: &str| {
        let mut session = figcraft_engine::Session::new();
        let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 894, "height": 844})).unwrap());
        session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 650, "y": 1050, "width": 80, "height": 80})).unwrap();
        session.execute("node.set", &json!({"id": frame, "props": {"overflow": overflow}})).unwrap();
        let mut ui = Ui::new(session);
        ui.run("proto.present", json!({"start": frame}));
        let mut presenter = ui.app.ui.present.take().unwrap();
        choose_device(&mut ui.app, &mut presenter, "iPhone 17");
        ui.app.ui.present = Some(presenter);
        ui.frame(vec![]);
        (ui, frame)
    };
    let start = pos2(720.0, 440.0);
    let drag = |ui: &mut Ui, to: Pos2| {
        ui.button(start, true);
        ui.frame(vec![egui::Event::PointerMoved(to)]);
        ui.button(to, false);
        ui.app.inspect()["presenter"].clone()
    };

    let (mut ui, frame) = on_phone("none");
    assert_eq!(ui.app.inspect()["presenter"]["scrollRange"], json!([0.0, 0.0]));
    assert_eq!(drag(&mut ui, start - vec2(100.0, 120.0))["scroll"], json!([0.0, 0.0]), "no scrolling stays clipped");
    assert_eq!(ui.app.session.doc().unwrap().node(frame).unwrap().width, 894.0);

    let (mut ui, frame) = on_phone("both");
    let range = &ui.app.inspect()["presenter"]["scrollRange"];
    assert!(range[0].as_f64().unwrap() > 0.0 && range[1].as_f64().unwrap() > 0.0, "{range}");
    let scroll = drag(&mut ui, start - vec2(100.0, 120.0))["scroll"].clone();
    assert!(scroll[0].as_f64().unwrap() > 0.0 && scroll[1].as_f64().unwrap() > 0.0, "{scroll}");
    assert_eq!(ui.app.session.doc().unwrap().node(frame).unwrap().width, 894.0);

    // The content keeps following a drag after the pointer leaves the screen, while the
    // device itself stays fixed on the stage.
    ui.frames(60, Vec::new);
    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1440.0, 900.0));
    let screen_before = layout(ui.app.ui.present.as_mut().unwrap(), area, FULL, 1.0).unwrap().screen;
    ui.button(start, true);
    ui.frame(vec![egui::Event::PointerMoved(pos2(300.0, 300.0))]);
    let during = ui.app.inspect()["presenter"].clone();
    assert!(during["scroll"][0].as_f64().unwrap() > 0.0, "{during}");
    assert_eq!(layout(ui.app.ui.present.as_mut().unwrap(), area, FULL, 1.0).unwrap().screen, screen_before);
    ui.button(pos2(300.0, 300.0), false);
}

fn doc_with_two_frames() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let a = d.create(page, NodeKind::Frame, "A", 0.0, 0.0, 200.0, 400.0).unwrap();
    let b = d.create(page, NodeKind::Frame, "B", 300.0, 0.0, 200.0, 400.0).unwrap();
    (d, a, b)
}

#[test]
fn closed_overlays_animate_out_unless_instant() {
    let (_, a, b) = doc_with_two_frames();
    let mut p = Presenter::new(a);
    let ov = |transition, opened| OverlayState {
        id: b,
        position: OverlayPosition::Center,
        close_on_outside: true,
        background: None,
        anchor: None,
        offset: None,
        anchor_to: OverlayAnchor::Screen,
        opened,
        transition,
        dur: 0.3,
        easing: Easing::EaseOut,
    };
    p.overlays.push(ov(Transition::Dissolve, 0.0));
    assert!(p.close_overlay(10.0));
    assert!(p.overlays.is_empty());
    assert_eq!(p.closing.len(), 1);
    assert_eq!(p.closing[0].0, 10.0, "fully open: the reverse starts now");
    // Closed half way through opening: it reverses from there.
    p.overlays.push(ov(Transition::Dissolve, 20.0));
    p.close_overlay(20.15);
    assert!((p.closing[1].0 - 20.0).abs() < 1e-9);
    // Instant overlays just go.
    p.overlays.push(ov(Transition::Instant, 30.0));
    p.close_overlay(31.0);
    assert_eq!(p.closing.len(), 2);
    assert!(!p.close_overlay(32.0), "nothing left to close");
}

#[test]
fn matching_by_name_path() {
    let (mut d, a, b) = doc_with_two_frames();
    let ga = d.create(a, NodeKind::Group, "Card", 0.0, 0.0, 10.0, 10.0).unwrap();
    let ra = d.create(ga, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
    let ra2 = d.create(ga, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
    let only_a = d.create(a, NodeKind::Rectangle, "Gone", 0.0, 0.0, 10.0, 10.0).unwrap();
    let gb = d.create(b, NodeKind::Group, "Card", 0.0, 0.0, 10.0, 10.0).unwrap();
    let rb = d.create(gb, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
    let rb2 = d.create(gb, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
    // Same name, different parent: no match.
    let _other = d.create(b, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = match_layers(&d, a, &d, b);
    assert_eq!(m, vec![(ga, gb), (ra, rb), (ra2, rb2)]);
    assert!(!m.iter().any(|(f, _)| *f == only_a));
    assert_eq!(name_path(&d, a, ra).as_deref(), Some("Card\u{1f}Box"));
    assert_eq!(name_path(&d, b, ra), None);
}

#[test]
fn smart_interpolate_tweens_matched_and_fades_the_rest() {
    let (mut d, a, b) = doc_with_two_frames();
    let ra = d.create(a, NodeKind::Rectangle, "Box", 0.0, 0.0, 20.0, 20.0).unwrap();
    let rb = d.create(b, NodeKind::Rectangle, "Box", 100.0, 200.0, 60.0, 40.0).unwrap();
    {
        let n = d.get_mut(ra).unwrap();
        n.fills = vec![Paint::solid(Color::new(1.0, 0.0, 0.0, 1.0))];
        n.corners.radii = [0.0; 4];
        n.opacity = 1.0;
    }
    {
        let n = d.get_mut(rb).unwrap();
        n.fills = vec![Paint::solid(Color::new(0.0, 0.0, 1.0, 1.0))];
        n.corners.radii = [20.0; 4];
        n.opacity = 0.5;
        // Rotate 90° about its centre.
        let c = (130.0, 220.0);
        n.transform = Affine::translate(c) * Affine::rotate(std::f64::consts::FRAC_PI_2) * Affine::translate((-30.0, -20.0));
    }
    let only_b = d.create(b, NodeKind::Rectangle, "New", 0.0, 0.0, 5.0, 5.0);
    let only_a = d.create(a, NodeKind::Rectangle, "Old", 0.0, 0.0, 5.0, 5.0).unwrap();
    let mid = smart_interpolate(&d, a, &d, b, 0.5);
    let n = mid.node(rb).unwrap();
    assert!((n.width - 40.0).abs() < 1e-9 && (n.height - 30.0).abs() < 1e-9);
    assert!((n.opacity - 0.75).abs() < 1e-6);
    assert!((n.corners.radii[0] - 10.0).abs() < 1e-9);
    let c = n.fills[0].solid_color().unwrap();
    assert!((c.r - 0.5).abs() < 0.02 && (c.b - 0.5).abs() < 0.02, "{c:?}");
    // Centre halfway between (10, 10) and (130, 220) in frame space; rotated 45°.
    let ctr = mid.world_transform(b).inverse() * mid.world_transform(rb) * Point::new(n.width / 2.0, n.height / 2.0);
    assert!((ctr.x - 70.0).abs() < 1e-6 && (ctr.y - 115.0).abs() < 1e-6, "{ctr:?}");
    let [aa, bb, ..] = n.transform.as_coeffs();
    assert!((bb.atan2(aa) - std::f64::consts::FRAC_PI_4).abs() < 1e-6);
    if let Ok(ob) = only_b {
        assert!((mid.node(ob).unwrap().opacity - 0.5).abs() < 1e-6);
    }
    // The source-only layer is copied into the destination frame, half faded.
    let copies: Vec<_> = mid.node(b).unwrap().children.iter().filter_map(|c| mid.node(*c)).filter(|n| n.name == "Old").collect();
    assert_eq!(copies.len(), 1);
    assert!((copies[0].opacity - 0.5).abs() < 1e-6);
    assert_ne!(copies[0].id, only_a);
    // At the end it is exactly the destination.
    let end = smart_interpolate(&d, a, &d, b, 1.0);
    assert_eq!(end.node(rb), d.node(rb));
    assert_eq!(end.node(b).unwrap().children, d.node(b).unwrap().children);
    // At the start the matched layer sits where the source was.
    let start = smart_interpolate(&d, a, &d, b, 0.0);
    let s = start.world_bounds(rb).unwrap();
    let f = start.world_bounds(b).unwrap();
    assert!((s.x0 - f.x0).abs() < 1e-6 && (s.y0 - f.y0).abs() < 1e-6 && (s.width() - 20.0).abs() < 1e-6);
}

/// A layer that only fades keeps its place and shape, a skew included, and so does what is in it.
#[test]
fn smart_interpolate_keeps_the_geometry_of_a_layer_that_only_fades() {
    let (mut d, a, b) = doc_with_two_frames();
    let mut card = |root, opacity| {
        let f = d.create(root, NodeKind::Frame, "Card", 0.0, 0.0, 100.0, 100.0).unwrap();
        let c = d.create(f, NodeKind::Rectangle, "Box", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(c).unwrap().transform = Affine::new([1.0, 0.0, -0.5, 1.0, 5.0, 10.0]);
        let n = d.get_mut(f).unwrap();
        n.transform = Affine::new([1.0, 0.0, 0.5, 1.0, 0.0, 0.0]);
        n.opacity = opacity;
        (f, c)
    };
    card(a, 1.0);
    let (f, c) = card(b, 0.5);
    let mid = smart_interpolate(&d, a, &d, b, 0.5);
    assert!((mid.node(f).unwrap().opacity - 0.75).abs() < 1e-6);
    assert_eq!(mid.node(f).unwrap().transform, d.node(f).unwrap().transform);
    assert_eq!(mid.node(c), d.node(c));
}

#[test]
fn smart_animate_renders_heavy_frames_at_a_resolution_that_keeps_up() {
    use draw::{ANIM_DETAIL_MIN, ANIM_FRAME_MS, next_anim_detail};
    // A slow frame lowers the next one's resolution, a quick one raises it back to full; it
    // never goes past full nor below the floor, and junk timings leave it be.
    assert!(next_anim_detail(1.0, 4.0 * ANIM_FRAME_MS) < 1.0);
    assert_eq!(next_anim_detail(0.5, ANIM_FRAME_MS / 100.0), 1.0);
    assert_eq!(next_anim_detail(1.0, 1e9), ANIM_DETAIL_MIN);
    for ms in [f64::NAN, f64::INFINITY, 0.0, -5.0] {
        assert_eq!(next_anim_detail(0.7, ms), 0.7, "{ms}");
    }
    assert_eq!(next_anim_detail(f64::NAN, ANIM_FRAME_MS), 1.0);
}

/// What a bouncy Smart Animate showed, read from the images the presenter uploaded: for each of its
/// frames, how far the red box had travelled (0 where it starts, 1 where it lands) and the image's
/// size; then the same for the screen it landed on.
struct Played {
    frames: Vec<(f64, [usize; 2])>,
    landed: (f64, [usize; 2]),
}

/// A red box moves 140 points down (and 50 across) between two 200 × 400 screens with a bouncy
/// Smart Animate, played frame by frame in the full-window presenter. Each frame starts once the
/// last is done, after the time `cost` gives for rendering it at a resolution (a fraction of the
/// device's).
fn play_heavy_bouncy(cost: fn(f64) -> f64) -> Played {
    let mut s = figcraft_engine::Session::new();
    let frame = |s: &mut figcraft_engine::Session, x: f64, name: &str| {
        id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 200, "height": 400, "name": name})).unwrap())
    };
    let (a, b) = (frame(&mut s, 0.0, "A"), frame(&mut s, 300.0, "B"));
    for (parent, x, y) in [(a, 10.0, 10.0), (b, 60.0, 150.0)] {
        let props = json!({"name": "Box", "fills": [{"type": "solid", "color": "#FF0000"}]});
        s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": 60, "height": 60, "parent": parent, "props": props})).unwrap();
    }
    let mut ui = Ui::new(s);
    ui.run("proto.present", json!({"start": a}));
    ui.frames(2, Vec::new);
    let p = ui.app.ui.present.as_mut().unwrap();
    p.anim_cost = Some(cost);
    p.uploaded.clear();
    // Started as a click does: the frame drawn next is the transition's first.
    p.go(b, Transition::SmartAnimate, Easing::Bouncy.seconds(300), Easing::Bouncy, ui.time + 1.0 / 60.0, true, false);
    let mut last = 0.0;
    for _ in 0..600 {
        ui.time += last / 1000.0;
        ui.frame(vec![]);
        let p = ui.app.ui.present.as_ref().unwrap();
        if p.anim.is_none() {
            break;
        }
        last = p.render_ms;
    }
    let p = ui.app.ui.present.as_ref().unwrap();
    assert!(p.anim.is_none(), "it lands");
    // The box's centre row in an image of the 400-point-high screen, as travel.
    let travel = |img: &egui::ColorImage| {
        let [w, h] = img.size;
        let rows: Vec<usize> =
            (0..w * h).filter(|i| matches!(img.pixels[*i].to_array(), [r, g, b, _] if r > 200 && g < 60 && b < 60)).map(|i| i / w).collect();
        assert!(!rows.is_empty(), "the box shows");
        let cy = rows.iter().sum::<usize>() as f64 / rows.len() as f64 + 0.5;
        (cy / h as f64 * 400.0 - 40.0) / 140.0
    };
    let smart = p.uploaded.iter().rposition(|(id, _)| id.is_none()).expect("it played");
    assert!(p.uploaded[..smart].iter().all(|(id, _)| id.is_none()), "the screen it lands on isn't rendered while it plays");
    let (_, landed) = p.uploaded[smart + 1..].iter().find(|(id, _)| *id == Some(b)).expect("the screen it lands on is drawn");
    Played { frames: p.uploaded[..=smart].iter().map(|(_, img)| (travel(img), img.size)).collect(), landed: (travel(landed), landed.size) }
}

/// A heavy pair of screens (8 frame budgets to render at the full resolution): the spring's quick
/// travel up to its first overshoot shows in steps instead of a jump, then overshoots and lands
/// where the box ends; its later frames are rendered smaller, the screen it lands on sharp.
#[test]
fn a_heavy_bouncy_smart_animate_shows_its_travel_and_lands_sharp() {
    use draw::ANIM_FRAME_MS;
    let played = play_heavy_bouncy(|detail| 8.0 * ANIM_FRAME_MS * detail * detail);
    let travel: Vec<f64> = played.frames.iter().map(|f| f.0).collect();
    assert!(travel[0].abs() < 0.03, "the first frame is where it starts, its render time isn't cut from the motion: {travel:?}");
    let top = travel.iter().copied().fold(f64::MIN, f64::max);
    assert!(top > 1.1, "it overshoots: {travel:?}");
    let rising: Vec<f64> = travel.iter().copied().take_while(|t| *t < top).collect();
    assert!(rising.iter().filter(|t| **t > 0.03).count() >= 3, "the travel shows in steps: {travel:?}");
    assert!(rising.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] < 0.5), "it moves on each frame and no frame skips most of the way: {travel:?}");
    assert!((played.landed.0 - 1.0).abs() < 0.03, "it lands where the box ends: {:?}", played.landed);
    let [full, _] = played.landed.1;
    assert!(played.frames[0].1[0].abs_diff(full) <= 1, "the first frame is at the full resolution: {:?}", played.frames);
    assert!((played.frames.last().unwrap().1[0] as f64) < full as f64 * 0.75, "later frames are smaller: {:?}", played.frames);
}

/// When much of a frame's time goes on work the resolution doesn't change (matching and tweening
/// the layers, say: here two frame budgets of a frame's eight), the resolution drops to its floor
/// and the frames, still over budget, come less often; the motion still shows in between and lands.
#[test]
fn a_bouncy_smart_animate_with_fixed_overhead_bottoms_out_and_still_shows_its_travel() {
    use draw::{ANIM_DETAIL_MIN, ANIM_FRAME_MS};
    let played = play_heavy_bouncy(|detail| 2.0 * ANIM_FRAME_MS + 6.0 * ANIM_FRAME_MS * detail * detail);
    let travel: Vec<f64> = played.frames.iter().map(|f| f.0).collect();
    let full = played.landed.1[0] as f64;
    assert!((played.frames.last().unwrap().1[0] as f64) < full * (ANIM_DETAIL_MIN + 0.05), "at the floor: {:?}", played.frames);
    let top = travel.iter().copied().fold(f64::MIN, f64::max);
    let rising: Vec<f64> = travel.iter().copied().take_while(|t| *t < top).collect();
    assert!(rising.iter().filter(|t| **t > 0.03).count() >= 2, "the travel still shows in between: {travel:?}");
    assert!((played.landed.0 - 1.0).abs() < 0.03, "it lands where the box ends: {:?}", played.landed);
}

/// The images of a Smart Animate of `ms` milliseconds between two variants of a component, one per frame, and of
/// the screen it lands on: the variants are `w` × `h` boxes of two colours with a red knob at the
/// left and at the right end, at the top of a 400 × 300 screen of small ellipses. A frame takes
/// `cost` at a resolution (a fraction of the device's).
fn play_change_to(w: f64, h: f64, ms: u32, cost: fn(f64) -> f64) -> (Vec<egui::ColorImage>, egui::ColorImage) {
    play_change_on(json!({"name": "Screen"}), w, h, ms, cost)
}

/// [`play_change_to`] on a screen with `props`.
fn play_change_on(props: serde_json::Value, w: f64, h: f64, ms: u32, cost: fn(f64) -> f64) -> (Vec<egui::ColorImage>, egui::ColorImage) {
    let (mut ui, screen) = start_change_on(props, w, h, ms, cost);
    for _ in 0..200 {
        ui.frame(vec![]);
        if ui.app.ui.present.as_ref().unwrap().anim.is_none() {
            break;
        }
    }
    let p = ui.app.ui.present.as_mut().unwrap();
    assert!(p.anim.is_none(), "it lands");
    assert!(p.anim_patch.is_none(), "and lets go of the image it kept");
    let landed = p.uploaded.iter().find(|(id, _)| *id == Some(screen)).expect("the screen it lands on is drawn").1.clone();
    (p.uploaded.drain(..).filter(|(id, _)| id.is_none()).map(|(_, img)| img).collect(), landed)
}

/// The presenter as the click that starts [`play_change_on`]'s motion leaves it, and its screen.
fn start_change_on(props: serde_json::Value, w: f64, h: f64, ms: u32, cost: fn(f64) -> f64) -> (Ui, NodeId) {
    start_knob(props, (w, h), 0.0, [0.0, w - 20.0], json!({"easing": "linear", "durationMs": ms}), cost)
}

/// [`start_change_on`] with the component `at` that far from the screen's left edge, its knob
/// moving between the places `knob` in it (past its ends too) with `timing`.
fn start_knob(
    props: serde_json::Value,
    (w, h): (f64, f64),
    at: f64,
    knob: [f64; 2],
    timing: serde_json::Value,
    cost: fn(f64) -> f64,
) -> (Ui, NodeId) {
    let mut s = figcraft_engine::Session::new();
    let mut ex = |cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    let fill = |c: &str| json!([{"type": "solid", "color": c}]);
    let variants: Vec<NodeId> = [("Left", knob[0], "#DDDDDD"), ("Right", knob[1], "#BBBBFF")]
        .into_iter()
        .map(|(state, x, c)| {
            let f = id(&ex(
                "frame.create",
                json!({"x": if state == "Left" { 500.0 } else { 1000.0 }, "y": 600, "width": w, "height": h, "name": format!("State={state}")}),
            ));
            ex("node.set", json!({"ids": [f], "props": {"fills": fill(c), "clipsContent": false}}));
            let knob = json!({"name": "Knob", "fills": fill("#FF0000")});
            ex("shape.rectangle", json!({"x": x, "y": 0, "width": 20, "height": 20, "parent": f, "props": knob}));
            id(&ex("component.create", json!({"ids": [f]})))
        })
        .collect();
    ex("component.combineVariants", json!({"ids": variants.clone()}));
    let mut change = json!({"id": variants[0], "trigger": {"type": "onClick"}, "action": {"type": "changeTo", "dest": variants[1]}, "transition": {"type": "smartAnimate"}});
    change.as_object_mut().unwrap().extend(timing.as_object().unwrap().clone());
    ex("proto.interaction.add", change);
    // Off the pixel grid, as a screen anywhere on a page can be.
    let screen = id(&ex("frame.create", json!({"x": 0.3, "y": 0.7, "width": 400, "height": 300, "name": "Screen"})));
    if props.as_object().is_some_and(|p| !p.is_empty()) {
        ex("node.set", json!({"ids": [screen], "props": props}));
    }
    for k in 0..40 {
        let dot = json!({"name": format!("Dot {k}"), "fills": fill("#112233")});
        ex(
            "shape.ellipse",
            json!({"x": 10.4 + f64::from(k % 10) * 38.0, "y": 60.6 + f64::from(k / 10) * 50.0, "width": 7, "height": 5, "parent": screen, "props": dot}),
        );
    }
    let inst = id(&ex("instance.create", json!({"component": variants[0], "x": at, "y": 0, "parent": screen})));
    let mut ui = Ui::new(s);
    ui.run("proto.present", json!({"start": screen}));
    ui.frames(2, Vec::new);
    let now = ui.time + 1.0 / 60.0;
    let p = ui.app.ui.present.as_mut().unwrap();
    p.anim_cost = Some(cost);
    p.uploaded.clear();
    assert!(p.fire(inst, 0, None, now), "the click changes the variant");
    (ui, screen)
}

/// What a screen shows outside its bounds stays in view when a motion inside it is too slow to
/// patch and is rendered whole: its frames are clipped as the screen at rest is.
#[test]
fn a_smart_animate_inside_a_screen_keeps_its_shadow_when_rendered_whole() {
    let shadow = json!({"effects": [{"type": "dropShadow", "color": "#000000", "offset": [0, 0], "radius": 20, "spread": 10}]});
    let (mut ui, _) = start_change_on(shadow, 200.0, 20.0, 300, |_| 200.0);
    let mut whole = 0;
    let mut clips = Vec::new();
    for _ in 0..200 {
        for m in present_meshes(&mut ui, 1.0) {
            whole += usize::from(m.name == "present-anim");
            clips.push(m.clip.intersect(m.rect));
        }
        if ui.app.ui.present.as_ref().unwrap().anim.is_none() {
            break;
        }
    }
    assert!(whole > 0, "it is rendered whole");
    let landed = *clips.last().unwrap();
    let screen = 400.0 * ui.app.ui.present.as_ref().unwrap().shown.unwrap().1.scale as f32;
    assert!(landed.width() > screen + 10.0, "the shadow shows at rest: {landed:?} for a screen {screen} wide");
    for c in &clips {
        assert!(c.contains_rect(landed.shrink(2.0)), "{c:?} shows less than {landed:?}");
    }
}

/// A motion cut short, by a change without one or by an edit, lets go of the image it kept, as
/// one that ends does.
#[test]
fn a_smart_animate_cut_short_lets_go_of_the_image_it_kept() {
    for edit in [false, true] {
        let (mut ui, screen) = start_change_on(json!({}), 200.0, 20.0, 300, |_| 1.0);
        ui.frame(vec![]);
        let now = ui.time;
        let p = ui.app.ui.present.as_mut().unwrap();
        assert!(p.anim.is_some() && p.anim_patch.is_some(), "it is playing");
        if edit {
            ui.run("node.set", json!({"ids": [screen], "props": {"name": "Renamed"}}));
            ui.frame(vec![]);
        } else {
            p.begin(Transition::Instant, 0.0, Easing::Linear, now);
        }
        let p = ui.app.ui.present.as_ref().unwrap();
        assert!(p.anim.is_none() && p.anim_patch.is_none(), "it stops and lets go: edit {edit}");
    }
}

/// A component that changes in place moves its own layers only: the rest of the screen keeps the
/// pixels it has once the motion is over, though rendering all of it takes too long for a frame.
#[test]
fn a_smart_animate_inside_a_screen_keeps_the_rest_of_it_sharp() {
    let (frames, landed) = play_change_to(200.0, 20.0, 300, |detail| 2.0 * draw::ANIM_FRAME_MS * detail * detail);
    let [w, h] = landed.size;
    let from = h / 6;
    for (k, f) in frames.iter().enumerate() {
        assert!(f.size[0] >= w && f.size[1] >= h, "frame {k} is at the full resolution: {:?} for {:?}", f.size, landed.size);
        for y in from..h {
            let (a, b) = (&f.pixels[y * f.size[0]..][..w], &landed.pixels[y * w..][..w]);
            let off = a.iter().zip(b).flat_map(|(a, b)| (0..3).map(|c| a[c].abs_diff(b[c]))).max().unwrap();
            assert!(off <= 2, "frame {k}, row {y}: {off} off");
        }
    }
    let knobs: Vec<usize> =
        frames.iter().filter_map(|f| f.pixels[..f.size[0]].iter().position(|p| p.r() > 200 && p.g() < 60 && p.b() < 60)).collect();
    assert_eq!(knobs.len(), frames.len(), "the knob shows in each frame");
    assert!(knobs.windows(2).all(|k| k[1] >= k[0]) && knobs.last() > knobs.first(), "and moves: {knobs:?}");
}

/// A small layer that moves past the edge of a screen that doesn't clip, on its way or only where
/// a spring overshoots, changes how far the screen's picture reaches: the rest of it stays sharp
/// and in place all the same, and the layer shows out there. So it does where the whole motion
/// needs a bigger texture than the display takes, though each frame of it fits one.
#[test]
fn a_smart_animate_past_the_edge_of_a_screen_keeps_the_rest_of_it_sharp() {
    let cost = |detail: f64| 2.0 * draw::ANIM_FRAME_MS * detail * detail;
    let linear = json!({"easing": "linear", "durationMs": 300});
    let bouncy = json!({"easing": "bouncy"});
    let cases = [
        ("right", 200.0, [100.0, 190.4], &linear, 1.0, (1.0, 16_384)),
        ("left", 0.0, [100.0, -10.4], &linear, -1.0, (1.0, 16_384)),
        ("back in", 200.0, [190.4, 100.0], &linear, 1.0, (1.0, 16_384)),
        ("right, overshooting", 200.0, [80.0, 180.0], &bouncy, 1.0, (1.0, 16_384)),
        ("left, overshooting", 0.0, [100.0, 0.0], &bouncy, -1.0, (1.0, 16_384)),
        ("across to the right, a small texture", 100.0, [-180.0, 360.0], &linear, 1.0, (2.0, 1024)),
        ("across to the left, a small texture", 100.0, [360.0, -180.0], &linear, -1.0, (2.0, 1024)),
        ("across, overshooting, a small texture", 100.0, [-180.0, 200.0], &bouncy, 1.0, (2.0, 1024)),
    ];
    for (name, at, knob, timing, side, (ppp, texture)) in cases {
        let (mut ui, screen) = start_knob(json!({"clipsContent": false}), (200.0, 20.0), at, knob, timing.clone(), cost);
        ui.hidpi = Some((ppp, texture));
        // Where the red knob ends on `side` and where the dots are, from the window's left edge and
        // the dots' top, and the dots' pixels.
        let mut shown = Vec::new();
        for _ in 0..400 {
            let before = ui.app.ui.present.as_ref().unwrap().uploaded.len();
            let meshes = present_meshes(&mut ui, ppp);
            let p = ui.app.ui.present.as_ref().unwrap();
            if let Some((id, img)) = p.uploaded.get(before) {
                let [w, _] = img.size;
                let at = |q: usize| (q % w, q / w);
                let dot = |c: &egui::Color32| c.r() < 40 && c.g() < 60 && c.b() < 80 && c.a() == 255;
                let red = |c: &egui::Color32| c.r() > 200 && c.g() < 60 && c.b() < 60;
                let dots: Vec<_> = img.pixels.iter().enumerate().filter(|(_, c)| dot(c)).map(|(q, _)| at(q)).collect();
                let (left, top) = (dots.iter().map(|d| d.0).min().unwrap(), dots.iter().map(|d| d.1).min().unwrap());
                let still: Vec<egui::Color32> =
                    (top - 5..top + 160 * ppp as usize).flat_map(|y| img.pixels[y * w + left - 5..][..370 * ppp as usize].to_vec()).collect();
                let reds = img.pixels.iter().enumerate().filter(|(_, c)| red(c)).map(|(q, _)| at(q).0 as f64);
                let end = if side > 0.0 { reds.fold(f64::MIN, f64::max) } else { reds.fold(f64::MAX, f64::min) };
                let m = &meshes[0];
                assert!(m.pixel_for_pixel(ppp), "{name}, frame {}: it is drawn at the full resolution: {m:?}", shown.len());
                let place = (f64::from(m.rect.min.x) + left as f64 / f64::from(ppp), f64::from(m.rect.min.y) + top as f64 / f64::from(ppp));
                let knob = m.rect.min.x + (end as f32 + 0.5) / ppp;
                assert!(m.clip.x_range().contains(knob), "{name}, frame {}: the knob isn't cut off: {m:?}", shown.len());
                shown.push((id.is_some(), (end - left as f64) / f64::from(ppp), place, still));
            }
            if p.anim.is_none() {
                break;
            }
        }
        assert!(ui.app.ui.present.as_ref().unwrap().anim.is_none(), "{name}: it lands");
        let (true, _, place, still) = shown.last().unwrap().clone() else { panic!("{name}: the screen it lands on is drawn: {screen:?}") };
        assert!(shown.len() > 5, "{name}: it plays");
        // The dots start 10 units into the screen and it is 400 wide.
        let past = |end: f64| if side > 0.0 { end > 391.0 } else { end < -12.0 };
        assert!(shown.iter().any(|(landed, end, ..)| !landed && past(*end)), "{name}: the knob shows past the edge");
        for (k, (_, _, at, pixels)) in shown.iter().enumerate() {
            assert!((at.0 - place.0).abs() < 0.01 && (at.1 - place.1).abs() < 0.01, "{name}, frame {k}: the dots are at {at:?}, not {place:?}");
            let off = pixels.iter().zip(&still).flat_map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c]))).max().unwrap();
            assert!(off <= 2, "{name}, frame {k}: the dots are {off} off");
        }
    }
}

/// Where a screen lets the prototype's background through (a fill with some transparency, rounded
/// corners, no fill), it does so throughout the motion: the design page's colour never shows.
#[test]
fn a_smart_animate_inside_a_see_through_screen_keeps_it_see_through() {
    let translucent = json!({"fills": [{"type": "solid", "color": "#3366CC", "opacity": 0.5}], "cornerRadius": 40});
    for props in [translucent, json!({"fills": []})] {
        let (frames, landed) = play_change_on(props.clone(), 200.0, 20.0, 300, |detail| 2.0 * draw::ANIM_FRAME_MS * detail * detail);
        let [w, h] = landed.size;
        let from = h / 6;
        assert!(landed.pixels[from * w..].iter().any(|p| p.a() < 200), "the screen is see-through: {props}");
        assert!(frames.len() > 2, "it plays: {}", frames.len());
        for (k, f) in frames.iter().enumerate() {
            assert!(f.size[0] >= w && f.size[1] >= h, "frame {k} is at the full resolution: {:?} for {:?}", f.size, landed.size);
            for y in from..h {
                let (a, b) = (&f.pixels[y * f.size[0]..][..w], &landed.pixels[y * w..][..w]);
                let off = a.iter().zip(b).flat_map(|(a, b)| (0..4).map(|c| a[c].abs_diff(b[c]))).max().unwrap();
                assert!(off <= 2, "{props}: frame {k}, row {y}: {off} off");
            }
        }
    }
}

/// A frame that takes too long for a quick motion is short in a slow one: that one stays sharp,
/// and the quick one gives up resolution to keep its in-between frames.
#[test]
fn a_slow_smart_animate_inside_a_screen_is_sharp_where_a_quick_one_keeps_up() {
    let smallest = |ms| {
        let (frames, landed) = play_change_to(200.0, 20.0, ms, |detail| 5.0 * draw::ANIM_FRAME_MS * detail * detail);
        frames.iter().map(|f| f.size[0]).min().unwrap() as f64 / landed.size[0] as f64
    };
    assert!(smallest(2000) >= 1.0, "the slow one is never drawn smaller");
    assert!(smallest(300) < 1.0, "the quick one is");
}

/// A change that fills the screen can't be redrawn in part: a heavy one still plays at a lower
/// resolution.
#[test]
fn a_smart_animate_of_a_whole_screen_in_place_still_keeps_up() {
    let (frames, landed) = play_change_to(400.0, 300.0, 300, |detail| 8.0 * draw::ANIM_FRAME_MS * detail * detail);
    assert!((frames.last().unwrap().size[0] as f64) < landed.size[0] as f64 * 0.75, "{:?} for {:?}", frames.last().unwrap().size, landed.size);
}

#[test]
fn scroll_offsets_fixed_and_sticky() {
    let (mut d, a, _) = doc_with_two_frames();
    d.get_mut(a).unwrap().overflow = Overflow::Vertical;
    let long = d.create(a, NodeKind::Rectangle, "Long", 0.0, 0.0, 200.0, 1000.0).unwrap();
    let fixed = d.create(a, NodeKind::Rectangle, "Bar", 0.0, 350.0, 200.0, 50.0).unwrap();
    let sticky = d.create(a, NodeKind::Rectangle, "Header", 0.0, 100.0, 200.0, 40.0).unwrap();
    d.get_mut(fixed).unwrap().scroll_position = ScrollPosition::Fixed;
    d.get_mut(sticky).unwrap().scroll_position = ScrollPosition::Sticky;
    assert_eq!(scroll_range(&d, a), (0.0, 600.0));
    d.get_mut(a).unwrap().overflow = Overflow::Horizontal;
    assert_eq!(scroll_range(&d, a), (0.0, 0.0));
    d.get_mut(a).unwrap().overflow = Overflow::Vertical;
    let mut s = HashMap::new();
    s.insert(a, (0.0, 50.0));
    let out = apply_scroll(&d, &s);
    let y = |doc: &Document, id| doc.world_bounds(id).unwrap().y0;
    assert_eq!(y(&out, long), -50.0);
    assert_eq!(y(&out, fixed), 350.0);
    assert_eq!(y(&out, sticky), 50.0);
    s.insert(a, (0.0, 300.0));
    let out = apply_scroll(&d, &s);
    assert_eq!(y(&out, long), -300.0);
    assert_eq!(y(&out, sticky), 0.0);
}

/// A page presented on an iPhone 16 (393×852): a tall screen A that scrolls vertically, with a
/// tab bar fixed to its bottom, a nested scrolling list and a layer at its end; screen B.
fn device_doc() -> (Document, NodeId, NodeId, NodeId, NodeId, NodeId) {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    if let NodeKind::Page { prototype, .. } = &mut d.get_mut(page).unwrap().kind {
        prototype.device = "iPhone 16".into();
    }
    let a = d.create(page, NodeKind::Frame, "A", 0.0, 0.0, 393.0, 2000.0).unwrap();
    let b = d.create(page, NodeKind::Frame, "B", 500.0, 0.0, 393.0, 1500.0).unwrap();
    for f in [a, b] {
        d.get_mut(f).unwrap().overflow = Overflow::Vertical;
    }
    let bar = d.create(a, NodeKind::Rectangle, "Tab bar", 0.0, 1940.0, 393.0, 60.0).unwrap();
    let n = d.get_mut(bar).unwrap();
    n.scroll_position = ScrollPosition::Fixed;
    n.constraints.vertical = VConstraint::Bottom;
    let list = d.create(a, NodeKind::Frame, "List", 0.0, 1200.0, 393.0, 300.0).unwrap();
    d.get_mut(list).unwrap().overflow = Overflow::Vertical;
    let item = d.create(list, NodeKind::Rectangle, "Item", 0.0, 700.0, 393.0, 100.0).unwrap();
    (d, a, b, bar, list, item)
}

fn player_on(d: Document, start: NodeId) -> Presenter {
    let mut p = Presenter::new(start);
    p.sync(&Arc::new(d), 0.0);
    p
}

#[test]
fn device_screen_clips_the_frame_and_it_scrolls_through_its_height() {
    let (mut d, a, _, bar, list, _) = device_doc();
    assert_eq!(viewport(&d, a), Some((393.0, 852.0)));
    // On the device the whole frame scrolls; at its own size nothing overflows it.
    assert_eq!(scroll_range_in(&d, a, viewport(&d, a)), (0.0, 1148.0));
    assert_eq!(scroll_range(&d, a), (0.0, 0.0));
    // Nested frames scroll within themselves.
    assert_eq!(scroll_range(&d, list), (0.0, 500.0));
    // The display copy is sized to the screen; the fixed tab bar moves to the screen's bottom.
    let mut p = player_on(d.clone(), a);
    let disp = p.display().unwrap();
    assert_eq!((disp.node(a).unwrap().width, disp.node(a).unwrap().height), (393.0, 852.0));
    assert_eq!(disp.world_bounds(bar).unwrap().y0, 792.0);
    // Scrolled, it stays there while the content moves.
    p.scroll_to(0.0, 400.0);
    let disp = p.display().unwrap();
    assert_eq!(disp.world_bounds(bar).unwrap().y0, 792.0);
    assert_eq!(disp.world_bounds(list).unwrap().y0, 800.0);
    p.scroll_to(0.0, 99_999.0);
    assert_eq!(p.scroll[&a], (0.0, 1148.0), "clamped to the range");
    // A top-level frame taller than the screen scrolls without an overflow setting (its own
    // range still clips nested content); without a device the frame shows whole.
    d.get_mut(a).unwrap().overflow = Overflow::None;
    assert_eq!(scroll_range_in(&d, a, viewport(&d, a)), (0.0, 1148.0));
    assert_eq!(scroll_range(&d, a), (0.0, 0.0));
    if let Some(pg) = d.page_of(a)
        && let NodeKind::Page { prototype, .. } = &mut d.get_mut(pg).unwrap().kind
    {
        prototype.device = "None".into();
    }
    assert_eq!(viewport(&d, a), None);
    // A frame wider than the screen scrolls sideways when it scrolls both ways.
    let (mut d, a, ..) = device_doc();
    let n = d.get_mut(a).unwrap();
    n.width = 800.0;
    n.overflow = Overflow::Both;
    assert_eq!(scroll_range_in(&d, a, viewport(&d, a)), (407.0, 1148.0));
}

#[test]
fn scroll_to_moves_every_scrolling_frame_around_the_layer() {
    let (d, a, _, _, list, item) = device_doc();
    let mut p = player_on(d.clone(), a);
    assert!(p.perform(&Action::ScrollTo { dest: item, offset: [0.0, 0.0] }, item, Transition::Instant, 0.0, Easing::Linear, None, 1.0));
    // The list brings the item to its top (as far as it scrolls), the screen brings the list.
    assert_eq!(p.scroll[&list], (0.0, 500.0));
    assert_eq!(p.scroll[&a], (0.0, 1148.0));
    // Animated, it gets there over the duration.
    let mut p = player_on(d, a);
    assert!(p.perform(&Action::ScrollTo { dest: list, offset: [0.0, 0.0] }, list, Transition::Dissolve, 0.3, Easing::Linear, None, 1.0));
    let anim = p.scroll_anim.as_ref().unwrap();
    assert_eq!(anim.frames, vec![(a, (0.0, 0.0), (0.0, 1148.0))]);
}

#[test]
fn navigating_resets_scroll_unless_it_preserves_it() {
    let (d, a, b, ..) = device_doc();
    let mut p = player_on(d, a);
    p.scroll_to(0.0, 600.0);
    assert!(p.perform(&Action::Navigate { dest: b, preserve_scroll: false }, a, Transition::Instant, 0.0, Easing::Linear, None, 1.0));
    assert_eq!(p.scroll.get(&b), None, "starts at the top");
    p.restart(a, 2.0);
    p.scroll_to(0.0, 1000.0);
    assert!(p.perform(&Action::Navigate { dest: b, preserve_scroll: true }, a, Transition::Instant, 0.0, Easing::Linear, None, 3.0));
    assert_eq!(p.scroll[&b], (0.0, 648.0), "kept, as far as B scrolls");
    // Back starts at the top again.
    assert!(p.perform(&Action::Back, b, Transition::Instant, 0.0, Easing::Linear, None, 4.0));
    assert_eq!((p.current, p.scroll.get(&a)), (a, None));
}

#[test]
fn sync_follows_edits_and_keeps_the_screen() {
    let (mut d, a, b, _, list, _) = device_doc();
    let mut p = player_on(d.clone(), a);
    p.go(b, Transition::Instant, 0.0, Easing::Linear, 1.0, true, false);
    p.scroll_to(0.0, 600.0);
    // The same document again changes nothing.
    let same = Arc::new(d.clone());
    p.sync(&same, 2.0);
    let rev = p.rev;
    p.sync(&same, 2.0);
    assert_eq!(p.rev, rev);
    // An edit is copied; the screen and its scroll stay (clamped to the new range).
    d.get_mut(b).unwrap().height = 1000.0;
    d.get_mut(b).unwrap().name = "B2".into();
    p.sync(&Arc::new(d.clone()), 3.0);
    assert_eq!(p.current, b);
    assert_eq!(p.inspect()["name"], "B2");
    assert_eq!(p.scroll[&b], (0.0, 148.0));
    assert_eq!(p.history.len(), 1);
    // The screen deleted: back to the start.
    d.remove(b).unwrap();
    p.sync(&Arc::new(d.clone()), 4.0);
    assert_eq!(p.current, a);
    assert!(p.history.is_empty() && p.scroll.is_empty());
    // Junk scroll offsets never panic and stay in range.
    p.scroll.insert(list, (f64::NAN, f64::INFINITY));
    p.sync(&Arc::new(d), 5.0);
    assert_eq!(p.scroll[&list], (0.0, 0.0));
}

#[test]
fn transitions_move_the_right_way() {
    let left = transition_frames(Transition::MoveIn { direction: Direction::Left }, 0.0);
    assert_eq!(left.to_off, (1.0, 0.0));
    assert_eq!(transition_frames(Transition::MoveIn { direction: Direction::Left }, 1.0).to_off, (0.0, 0.0));
    let push = transition_frames(Transition::Push { direction: Direction::Top }, 0.5);
    assert_eq!(push.from_off, (0.0, -0.5));
    assert_eq!(push.to_off, (0.0, 0.5));
    let out = transition_frames(Transition::MoveOut { direction: Direction::Right }, 0.25);
    assert!(out.from_on_top);
    assert_eq!(out.from_off, (0.25, 0.0));
    assert_eq!(transition_frames(Transition::Dissolve, 0.3).to_alpha, 0.3);
    assert_eq!(transition_frames(Transition::Instant, 0.0).from_alpha, 0.0);
    let r = Transition::SlideIn { direction: Direction::Bottom }.reversed();
    assert_eq!(r, Transition::SlideOut { direction: Direction::Top });
}

#[test]
fn overlay_positions() {
    let base = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 800.0));
    let size = vec2(200.0, 100.0);
    assert_eq!(overlay_rect(OverlayPosition::Center, base, size, None, None).min, pos2(100.0, 350.0));
    assert_eq!(overlay_rect(OverlayPosition::BottomCenter, base, size, None, None).min, pos2(100.0, 700.0));
    assert_eq!(overlay_rect(OverlayPosition::TopRight, base, size, None, None).min, pos2(200.0, 0.0));
    let anchor = Rect::from_min_size(pos2(30.0, 40.0), vec2(50.0, 20.0));
    assert_eq!(overlay_rect(OverlayPosition::Manual, base, size, Some(anchor), None).min, pos2(30.0, 60.0));
}

/// Smart animate renders a temporary document per animation frame; keep that cheap.
#[test]
fn smart_animate_frame_cost() {
    let (mut d, a, b) = doc_with_two_frames();
    for (f, dx) in [(a, 0.0), (b, 40.0)] {
        for i in 0..40 {
            let r = d.create(f, NodeKind::Rectangle, &format!("Row {i}"), dx + 10.0, 10.0 + f64::from(i) * 9.0, 120.0, 8.0).unwrap();
            d.get_mut(r).unwrap().corners.radii = [4.0; 4];
        }
    }
    let t0 = std::time::Instant::now();
    let n = 10;
    for k in 0..n {
        let tmp = smart_interpolate(&d, a, &d, b, f64::from(k) / f64::from(n));
        assert!(figcraft_render::render_node(&tmp, b, 2.0).is_some());
    }
    let per = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
    eprintln!("smart animate: {per:.2} ms per frame (80 layers, 400x800 px)");
}

#[test]
fn tall_frame_detail_plan_renders_the_view_at_device_scale() {
    use figcraft_geom::Rect as PageRect;
    let bounds = PageRect::new(0.0, 0.0, 1440.0, 9701.0);
    let visible = PageRect::new(0.0, 0.0, 1440.0, 860.0);
    let side = 16382.0;
    assert!(actions::texture_scale_for(bounds, 2.0, side) < 1.1, "the whole frame is capped below device scale");
    let r = actions::detail_plan(bounds, visible, 2.0, side).expect("a capped frame gets a detail");
    assert!(r.x0 <= visible.x0 && r.y0 <= visible.y0 && r.x1 >= visible.x1 && r.y1 >= visible.y1, "covers the view");
    assert!(r.x0 >= bounds.x0 && r.y0 >= bounds.y0 && r.x1 <= bounds.x1 && r.y1 <= bounds.y1, "inside the frame");
    assert!(r.width() * 2.0 <= side && r.height() * 2.0 <= side);
    assert!(r.width() * r.height() * 4.0 <= 16_777_216.0);
    let small = PageRect::new(0.0, 0.0, 1440.0, 900.0);
    assert!(actions::detail_plan(small, PageRect::new(0.0, 0.0, 1440.0, 860.0), 2.0, side).is_none());
}

#[test]
fn presenting_a_tall_frame_on_a_hidpi_display_draws_the_view_at_device_scale() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 1440, "height": 9701})).unwrap());
    session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    let mut ui = Ui::new(session);
    ui.hidpi = Some((2.0, 16_384));
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    ui.frames(2, Vec::new);
    settle_detail(&mut ui);

    let textures = ui.ctx.tex_manager();
    let textures = textures.read();
    let present: Vec<_> = textures.allocated().filter(|(_, m)| m.name.starts_with("present-")).map(|(_, m)| m.size).collect();
    assert!(!present.is_empty());
    assert!(present.iter().any(|s| s[0] >= 2878), "some texture shows the view at 2 px a unit: {present:?}");
    for s in &present {
        // The scale caps the area; each side then rounds up to a whole pixel.
        assert!(s[0] * s[1] <= 16_777_216 + s[0] + s[1] && s[0] <= 16_384 && s[1] <= 16_384, "{s:?}");
    }
}

/// A tall frame on a 2x display, presented, and the page area its detail texture shows.
fn tall_hidpi(side: usize) -> Ui {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 1440, "height": 9701})).unwrap());
    session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
    let mut ui = Ui::new(session);
    ui.hidpi = Some((2.0, side));
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    ui.frames(2, Vec::new);
    settle_detail(&mut ui);
    ui
}

/// The detail asked for so far arrives (it renders on the worker's thread), and a frame shows it.
fn settle_detail(ui: &mut Ui) {
    let ctx = ui.ctx.clone();
    ui.app.ui.present.as_mut().unwrap().settle_detail(&ctx);
    ui.frame(vec![]);
}

fn detail_bounds(ui: &Ui) -> Option<figcraft_geom::Rect> {
    ui.app.ui.present.as_ref().and_then(|p| p.detail.as_ref().map(|(_, d)| d.bounds))
}

/// The number of the last detail render asked of the worker.
fn detail_asked(ui: &Ui) -> Option<u64> {
    ui.app.ui.present.as_ref().and_then(|p| p.detail_asked.map(|a| a.seq))
}

/// [`Presenter::detail_texture`] for a still view once the render it asks for has arrived.
fn detail_now(
    p: &mut Presenter,
    ctx: &egui::Context,
    doc: &Document,
    whole: figcraft_geom::Rect,
    view: figcraft_geom::Rect,
    now: f64,
) -> Option<FrameTex> {
    let id = p.current;
    p.detail_texture(ctx, doc, id, 2.0, whole, view, false, now);
    p.settle_detail(ctx);
    p.detail_texture(ctx, doc, id, 2.0, whole, view, false, now)
}

#[test]
fn the_detail_is_kept_while_nothing_changes_and_made_again_when_the_frame_does() {
    let mut ui = tall_hidpi(16_384);
    let tex_id = |ui: &Ui| ui.app.ui.present.as_ref().and_then(|p| p.detail.as_ref().map(|(_, d)| d.tex.id()));
    let first = tex_id(&ui).expect("a detail is drawn");
    let bounds = detail_bounds(&ui).unwrap();
    assert!(
        bounds.x0 == 0.0 && bounds.y0 == 0.0 && bounds.x1 == 1440.0 && bounds.y1 > 860.0 && bounds.y1 < 9701.0,
        "the view and a margin: {bounds:?}"
    );
    let asked = detail_asked(&ui);
    ui.frames(5, Vec::new);
    assert_eq!(tex_id(&ui), Some(first), "the same view makes no new render");
    assert_eq!(detail_asked(&ui), asked, "nor asks for one");
    let rect = ui.app.session.doc().unwrap().node(ui.app.session.doc().unwrap().first_page().unwrap()).unwrap().children[0];
    let child = ui.app.session.doc().unwrap().node(rect).unwrap().children[0];
    ui.run("node.set", json!({"id": child, "props": {"x": 120}}));
    ui.frames(3, Vec::new);
    settle_detail(&mut ui);
    assert_ne!(tex_id(&ui), Some(first), "an edit renders the detail again");
}

#[test]
fn a_view_a_rounding_error_past_the_frame_keeps_its_detail() {
    let mut ui = tall_hidpi(16_384);
    let ctx = ui.ctx.clone();
    let doc = ui.app.session.doc().unwrap().clone();
    let now = ui.time;
    let p = ui.app.ui.present.as_mut().unwrap();
    let id = p.current;
    let whole = figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 9701.0);
    // The screen-to-page round trip can put the view a hair outside the frame.
    let view = figcraft_geom::Rect::new(-1e-9, 0.0, 1440.0 + 1e-9, 860.0);
    let first = detail_now(p, &ctx, &doc, whole, view, now).expect("a detail").tex.id();
    let asked = p.detail_asked.map(|a| a.seq);
    let again = p.detail_texture(&ctx, &doc, id, 2.0, whole, view, false, now).expect("a detail").tex.id();
    assert_eq!(again, first, "the same view reuses its detail");
    assert_eq!(p.detail_asked.map(|a| a.seq), asked, "instead of asking for a new one");
}

/// A tall frame made short enough for one texture at device scale needs no detail: the last one,
/// still covering the view at that scale, does not stand in over the new whole-frame texture.
#[test]
fn a_frame_that_no_longer_needs_a_detail_drops_its_last_one() {
    let mut ui = tall_hidpi(16_384);
    let ctx = ui.ctx.clone();
    let doc = ui.app.session.doc().unwrap().clone();
    let now = ui.time;
    let p = ui.app.ui.present.as_mut().unwrap();
    let id = p.current;
    let view = figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 860.0);
    detail_now(p, &ctx, &doc, figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 9701.0), view, now).expect("a detail");
    let short = figcraft_geom::Rect::new(0.0, 0.0, 1440.0, 900.0);
    assert!(p.detail_texture(&ctx, &doc, id, 2.0, short, view, false, now).is_none());
}

/// A change of scale (a zoom, a resize, a move to another display) is motion too (#2187): the frame
/// it happens in renders no detail, and once the view is still a detail for it is rendered.
#[test]
fn a_change_of_scale_renders_the_detail_once_the_view_is_still() {
    let mut ui = tall_hidpi(16_384);
    let tex_id = |ui: &Ui| ui.app.ui.present.as_ref().and_then(|p| p.detail.as_ref().map(|(_, d)| d.tex.id()));
    let first = tex_id(&ui).expect("a detail is drawn");
    ui.hidpi = Some((3.0, 16_384));
    ui.frames(1, Vec::new);
    assert_eq!(tex_id(&ui), Some(first), "the frame the scale changes renders no detail");
    ui.frames(2, Vec::new);
    settle_detail(&mut ui);
    assert_ne!(tex_id(&ui), Some(first), "once still, a detail at the new scale");
}

/// While the view moves, the detail is drawn only while it covers the whole view: past its edge
/// the capped whole-frame texture shows alone, so no sharp/soft boundary crosses the view, and
/// once the view settles a detail for it is rendered.
#[test]
fn a_moving_view_past_its_detail_shows_the_capped_frame_alone_until_it_settles() {
    use figcraft_geom::Rect as R;
    let mut ui = tall_hidpi(16_384);
    let ctx = ui.ctx.clone();
    let doc = ui.app.session.doc().unwrap().clone();
    let now = ui.time;
    let p = ui.app.ui.present.as_mut().unwrap();
    let id = p.current;
    let whole = R::new(0.0, 0.0, 1440.0, 9701.0);
    let covers = |b: R, v: R| b.x0 <= v.x0 && b.y0 <= v.y0 && b.x1 >= v.x1 && b.y1 >= v.y1;
    let first = detail_now(p, &ctx, &doc, whole, R::new(0.0, 0.0, 1440.0, 860.0), now).expect("a detail");
    // Moving within the detail's margin: it is reused.
    let shift = (first.bounds.y1 - 860.0) / 2.0;
    assert!(shift > 0.0, "{:?}", first.bounds);
    let inside = R::new(0.0, shift, 1440.0, 860.0 + shift);
    let moved = p.detail_texture(&ctx, &doc, id, 2.0, whole, inside, true, now).expect("still covered");
    assert_eq!(moved.tex.id(), first.tex.id());
    // Moving past its edge: no detail, the capped texture shows alone.
    let past = R::new(0.0, first.bounds.y1 - 430.0, 1440.0, first.bounds.y1 + 430.0);
    assert!(!covers(first.bounds, past));
    assert!(p.detail_texture(&ctx, &doc, id, 2.0, whole, past, true, now).is_none(), "the old detail is not drawn over part of the view");
    // Settled there: a new detail for that view.
    let settled = detail_now(p, &ctx, &doc, whole, past, now).expect("a new detail");
    assert_ne!(settled.tex.id(), first.tex.id());
    assert!(covers(settled.bounds, past), "{:?} covers {past:?}", settled.bounds);
}

/// An animated GIF in a tall frame: when it moves on to its next frame, the detail over it is
/// rendered again at that frame (#2187).
#[test]
fn an_animated_gif_in_a_tall_frame_gets_a_new_detail_at_its_next_frame() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 1440, "height": 9701})).unwrap());
    session
        .execute("image.place", &json!({"data": crate::idle_tests::animated_gif(), "parent": frame, "x": 10, "y": 10, "width": 400, "height": 400}))
        .unwrap();
    let mut ui = Ui::new(session);
    ui.hidpi = Some((2.0, 16_384));
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    ui.frames(2, Vec::new);
    settle_detail(&mut ui);
    let detail = |ui: &Ui| ui.app.ui.present.as_ref().and_then(|p| p.detail.as_ref().map(|(_, d)| (d.tex.id(), d.key.2)));
    let (first, gif_frame) = detail(&ui).expect("a detail is drawn");
    // The GIF shows each frame for 100 ms.
    ui.time += 0.1;
    ui.frame(vec![]);
    settle_detail(&mut ui);
    let (next, next_frame) = detail(&ui).expect("a detail is drawn");
    assert_ne!(next_frame, gif_frame, "the GIF moved on");
    assert_ne!(next, first, "a new detail shows its next frame");
}

#[test]
fn a_still_view_keeps_its_detail_at_fractional_scales() {
    // Frame widths that give fractional fit-width scales: the view's page rect then comes back
    // from the screen with rounding, a hair past the frame's edge.
    let mut with_detail = 0;
    for w in [1001.3, 1111.1, 1234.5, 1337.7, 1440.9, 1555.5, 1666.6, 1777.7, 1888.8, 1999.9, 2345.6] {
        let mut session = figcraft_engine::Session::new();
        let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": w, "height": 9701})).unwrap());
        session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
        let mut ui = Ui::new(session);
        ui.hidpi = Some((2.0, 16_384));
        ui.run("proto.present", json!({"start": frame}));
        ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
        ui.frames(2, Vec::new);
        settle_detail(&mut ui);
        let tex_id = |ui: &Ui| ui.app.ui.present.as_ref().and_then(|p| p.detail.as_ref().map(|(_, d)| d.tex.id()));
        let Some(first) = tex_id(&ui) else { continue };
        with_detail += 1;
        let asked = detail_asked(&ui);
        ui.frames(4, Vec::new);
        assert_eq!(tex_id(&ui), Some(first), "width {w}: a still view keeps its detail");
        assert_eq!(detail_asked(&ui), asked, "width {w}: and asks for no new one");
    }
    assert!(with_detail >= 3, "most of these widths need a detail texture: {with_detail}");
}

#[test]
fn detail_plan_edge_cases() {
    use figcraft_geom::Rect as R;
    let bounds = R::new(0.0, 0.0, 1440.0, 9701.0);
    let side = 16382.0;
    // Nothing in view, an empty or invalid view, a bad scale: no detail.
    for v in [R::new(0.0, 10_000.0, 1440.0, 11_000.0), R::new(0.0, 100.0, 0.0, 100.0)] {
        assert!(actions::detail_plan(bounds, v, 2.0, side).is_none(), "{v:?}");
    }
    for px in [0.0, -1.0, f64::NAN] {
        assert!(actions::detail_plan(bounds, R::new(0.0, 0.0, 1440.0, 860.0), px, side).is_none(), "{px}");
    }
    // Partly outside: the part inside.
    let r = actions::detail_plan(bounds, R::new(0.0, -500.0, 1440.0, 360.0), 2.0, side).unwrap();
    assert!(r.y0 == 0.0 && r.y1 >= 360.0, "{r:?}");
    // A view whose quarter margin passes the detail's pixel cap gets a smaller margin that fits,
    // well under the whole frame's cap.
    let r = actions::detail_plan(bounds, R::new(0.0, 3000.0, 1440.0, 4000.0), 2.0, side).unwrap();
    assert!(r.height() > 1000.0 && r.height() < 1500.0 && r.width() * r.height() * 4.0 < 16_777_216.0 / 1.5, "{r:?}");
    // A view past the detail's cap but not the whole frame's gets no margin, and is still drawn at
    // device scale.
    let big = R::new(0.0, 1000.0, 1440.0, 3000.0);
    assert_eq!(actions::detail_plan(bounds, big, 2.0, side), Some(big));
    assert_eq!(actions::texture_scale_for(big, 2.0, side), 2.0);
    // A view past the caps by itself is returned as it is.
    let tall = R::new(0.0, 1000.0, 1440.0, 5000.0);
    assert_eq!(actions::detail_plan(bounds, tall, 2.0, side), Some(tall));
    // A small texture limit: the view alone is over it, so it is the view.
    let view = R::new(0.0, 0.0, 1440.0, 860.0);
    assert_eq!(actions::detail_plan(bounds, view, 2.0, 2048.0), Some(view));
}

#[test]
fn the_detail_replaces_the_whole_frame_texture_instead_of_drawing_over_it() {
    // A frame with no fill holding a 50% rectangle: both textures start from a transparent pixmap,
    // so drawn over each other the rectangle would count twice (75%, not 50%). Wider than the
    // window, it is shown at a fractional zoom.
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 1500, "height": 9701, "props": {"fills": []}})).unwrap());
    let r =
        id(&session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 0, "y": 0, "width": 1500, "height": 9701})).unwrap());
    session.execute("node.set", &json!({"id": r, "props": {"fill": "#ff0000", "opacity": 0.5}})).unwrap();
    let mut ui = Ui::new(session);
    ui.hidpi = Some((1.5, 16_384));
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    ui.frames(2, Vec::new);
    // Scrolled part way down, so the detail starts at no whole page or screen position.
    ui.app.ui.present.as_mut().unwrap().pan = Some((0.0, 3000.37));
    ui.frames(2, Vec::new);
    settle_detail(&mut ui);

    // The pixel's alpha is the rectangle's 0.5 in the whole-frame render and in the detail render.
    let doc = ui.app.session.doc().unwrap();
    let alpha = |pix: &figcraft_render::Pixmap| pix.data()[3];
    let whole = figcraft_render::render_node(doc, frame, 0.5).unwrap();
    let detail = figcraft_render::render_area(doc, &[frame], figcraft_geom::Rect::new(0.0, 0.0, 100.0, 100.0), 2.0).unwrap();
    assert!((i32::from(alpha(&whole)) - 128).abs() <= 1 && (i32::from(alpha(&detail)) - 128).abs() <= 1);

    // On screen, no whole-frame texture is drawn under the detail: one texture covers its centre.
    let present = present_meshes(&mut ui, 1.5);
    let detail = present.iter().find(|m| m.name.starts_with("present-detail-")).expect("the detail is drawn");
    let centre = detail.rect.intersect(detail.clip).center();
    let covering: Vec<_> = present.iter().filter(|m| m.rect.contains(centre) && m.clip.contains(centre)).map(|m| m.name.as_str()).collect();
    assert_eq!(covering.len(), 1, "only the detail covers the view's centre:: {covering:?}");
    // The detail and the frame's texture under it are drawn on one device-pixel grid, the detail
    // pixel for pixel: it starts a whole number of device pixels from where the frame is drawn,
    // its own page offset, so nothing jumps or shows a seam where one gives way to the other
    // (#3049). Snapped each on its own, the two would land on different grids.
    for m in &present {
        assert!(on_device_pixels(m.rect.min, 1.5), "{m:?}");
    }
    assert!(detail.pixel_for_pixel(1.5), "{detail:?}");
    let (_, place, _) = ui.app.ui.present.as_ref().unwrap().shown.unwrap();
    let bounds = detail_bounds(&ui).unwrap();
    let px = place.scale * 1.5;
    let offset = egui::vec2(((bounds.x0 - place.page_min.0) * px) as f32, ((bounds.y0 - place.page_min.1) * px) as f32);
    assert!((offset - offset.round()).length() < 1e-2, "the detail starts on the frame's pixel grid: {offset:?}");
    let frame_at = (place.origin.to_vec2() * 1.5).round();
    assert!((detail.rect.min.to_vec2() * 1.5 - frame_at - offset).length() < 1e-2, "{detail:?} at {offset:?} from {frame_at:?}");
}

/// A texture of the presenter as drawn: its name, its size in pixels, the rect it covers and the
/// clip it is drawn in.
#[derive(Debug)]
struct PresentMesh {
    name: String,
    size: [usize; 2],
    rect: egui::Rect,
    clip: egui::Rect,
}

impl PresentMesh {
    /// Drawn at its own size on a display of `ppp`: one texture pixel a device pixel.
    fn pixel_for_pixel(&self, ppp: f32) -> bool {
        (self.rect.width() * ppp - self.size[0] as f32).abs() < 1e-2 && (self.rect.height() * ppp - self.size[1] as f32).abs() < 1e-2
    }
}

/// The presenter's textures drawn in the next frame, on a display of `ppp`.
fn present_meshes(ui: &mut Ui, ppp: f32) -> Vec<PresentMesh> {
    let out = ui.frame_output(Vec::new());
    let prims = ui.ctx.tessellate(out.shapes, ppp);
    let textures: std::collections::HashMap<egui::TextureId, (String, [usize; 2])> =
        ui.ctx.tex_manager().read().allocated().map(|(id, m)| (*id, (m.name.clone(), m.size))).collect();
    prims
        .iter()
        .filter_map(|prim| match &prim.primitive {
            egui::epaint::Primitive::Mesh(m) => textures.get(&m.texture_id).filter(|(n, _)| n.starts_with("present-")).map(|(name, size)| {
                let rect = m.vertices.iter().fold(egui::Rect::NOTHING, |r, v| r.union(egui::Rect::from_min_max(v.pos, v.pos)));
                PresentMesh { name: name.clone(), size: *size, rect, clip: prim.clip_rect }
            }),
            _ => None,
        })
        .collect()
}

fn on_device_pixels(p: egui::Pos2, ppp: f32) -> bool {
    let whole = |v: f32| (v * ppp - (v * ppp).round()).abs() < 1e-3;
    whole(p.x) && whole(p.y)
}

/// A presented frame at 100% shows its texture pixel for pixel: on whole device pixels and at the
/// texture's own size, not stretched half a pixel over (#3049).
#[test]
fn a_frame_at_100_percent_draws_its_texture_on_device_pixels() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "x": 0.3, "y": 0.6, "width": 375.3, "height": 200.7})).unwrap());
    session.execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
    let mut ui = Ui::new(session);
    ui.hidpi = Some((1.5, 16_384));
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::Actual;
    ui.frames(2, Vec::new);

    let drawn = present_meshes(&mut ui, 1.5);
    assert!(!drawn.is_empty(), "the frame is drawn");
    for m in drawn {
        assert!(on_device_pixels(m.rect.min, 1.5) && m.pixel_for_pixel(1.5), "{m:?}");
    }
}

/// On a device the frame fills the screen it is clipped to: moved onto device pixels, it moves
/// with that screen, leaving no sliver of it uncovered at any display density (#3049).
#[test]
fn a_frame_on_a_device_covers_its_screen_on_device_pixels() {
    for ppp in [1.1, 1.25, 1.5, 1.75] {
        let mut session = figcraft_engine::Session::new();
        let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 393, "height": 852})).unwrap());
        session.execute("proto.settings", &json!({"device": "iPhone 16"})).unwrap();
        let mut ui = Ui::new(session);
        ui.hidpi = Some((ppp, 16_384));
        ui.run("proto.present", json!({"start": frame}));
        ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::Actual;
        ui.frames(2, Vec::new);

        let drawn = present_meshes(&mut ui, ppp);
        assert!(!drawn.is_empty(), "the frame is drawn at {ppp}");
        for m in drawn {
            assert!(on_device_pixels(m.rect.min, ppp) && m.pixel_for_pixel(ppp), "{ppp}: {m:?}");
            assert!(m.rect.min.x <= m.clip.min.x + 1e-3 && m.rect.min.y <= m.clip.min.y + 1e-3, "the screen's corner shows at {ppp}: {m:?}");
        }
    }
}

#[test]
fn base_parts_leave_the_hole_out() {
    use egui::{Rect, pos2};
    let clip = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));
    assert_eq!(draw::base_parts(clip, None), vec![clip]);
    let hole = Rect::from_min_max(pos2(10.0, 20.0), pos2(60.0, 70.0));
    let parts = draw::base_parts(clip, Some(hole));
    assert_eq!(parts.len(), 4);
    let area: f32 = parts.iter().map(|r| r.width() * r.height()).sum();
    assert_eq!(area, 100.0 * 100.0 - 50.0 * 50.0);
    assert!(parts.iter().all(|r| !r.intersects(hole.shrink(0.01))));
    assert!(draw::base_parts(clip, Some(clip)).is_empty());
}

/// The preview pane's 24 pt bar buttons paint their glyphs at 16 pt (#2238).
#[test]
fn pane_bar_buttons_paint_16pt() {
    use super::layout::Chrome;
    use super::player::player;
    use crate::header_icon_size_tests::{painted_rects, paints_icon_at_button_size};
    use crate::icons::Icon;
    let (d, a, ..) = device_doc();
    let mut p = player_on(d, a);
    let pane = Chrome { pane: true, bar_h: 32.0, pad: 12.0, round: 8, keys: false, view_only: false, pop: None, covered_right: 0.0, follow: false };
    let painted = painted_rects(None, |ui| {
        player(&mut p, ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 500.0)), 0.0, pane);
    });
    for icon in [Icon::Close, Icon::Play, Icon::Reset, Icon::Frame] {
        assert!(paints_icon_at_button_size(&painted, icon), "{icon:?} is not 16 pt");
    }
}

#[test]
fn without_a_device_fixed_and_sticky_layers_keep_to_the_window_to_the_end_of_the_page() {
    // Fixed (#2430): without a device, a frame taller than the window scrolled its content, then
    // panned whole through the window, taking a fixed header and a sticky bar off its top.
    let mut session = figcraft_engine::Session::new();
    let frame =
        id(&session.execute("node.create", &json!({"type": "frame", "width": 1440, "height": 1200, "props": {"overflow": "vertical"}})).unwrap());
    let mut layer = |y: f64, height: f64, position: &str| {
        let r = id(&session
            .execute("node.create", &json!({"type": "rectangle", "parent": frame, "x": 0, "y": y, "width": 1440, "height": height}))
            .unwrap());
        session.execute("node.set", &json!({"id": r, "props": {"scrollPosition": position}})).unwrap();
        r
    };
    let page = layer(0.0, 4000.0, "scrolls");
    let header = layer(0.0, 80.0, "fixed");
    let sticky = layer(300.0, 40.0, "sticky");
    let mut ui = Ui::new(session);
    ui.run("proto.present", json!({"start": frame}));
    ui.app.ui.present.as_mut().unwrap().view.scale = PresentScale::FitWidth;
    ui.frames(2, Vec::new);
    let wheel = || {
        vec![
            egui::Event::PointerMoved(pos2(720.0, 500.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                source: egui::MouseWheelSource::Unknown,
                delta: vec2(0.0, -1000.0),
                phase: egui::TouchPhase::Move,
                modifiers: Default::default(),
            },
        ]
    };
    ui.frames(20, wheel);
    ui.frames(60, Vec::new);
    // The full-window player's area, under its bar.
    let area = Rect::from_min_max(pos2(0.0, 40.0), pos2(1440.0, 900.0));
    let l = layout(ui.app.ui.present.as_mut().unwrap(), area, FULL, 1.0).unwrap();
    let on_screen = |id| l.place.rect(l.disp.world_bounds(id).unwrap());
    assert!(on_screen(page).min.y < area.min.y - 3000.0, "scrolled to the end of the page: {:?}", on_screen(page));
    assert!((on_screen(header).min.y - area.min.y).abs() < 1.0, "the fixed header stays at the window's top: {:?}", on_screen(header));
    assert!((on_screen(sticky).min.y - area.min.y).abs() < 1.0, "the sticky bar holds at the window's top: {:?}", on_screen(sticky));
}

#[test]
fn the_presenter_keeps_a_bounded_number_of_frame_textures() {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let frames: Vec<NodeId> =
        (0..super::actions::MAX_TEXTURES + 4).map(|i| d.create(page, NodeKind::Frame, "F", i as f64 * 120.0, 0.0, 100.0, 100.0).unwrap()).collect();
    let mut p = player_on(d.clone(), frames[0]);
    let ctx = egui::Context::default();
    for id in &frames {
        p.texture(&ctx, &d, *id, 1.0, 0.0).expect("a frame is drawn");
    }
    assert_eq!(p.textures.len(), super::actions::MAX_TEXTURES, "the textures held are capped");
    assert!(p.textures.contains_key(frames.last().unwrap()), "the frame drawn last is kept");
    assert!(p.textures.contains_key(&p.current), "the frame presented is kept, though it was drawn first");
    assert!(!p.textures.contains_key(&frames[1]), "the least recently drawn other frame is let go");
}

#[test]
fn a_frames_texture_is_kept_across_an_unrelated_edit_and_replaced_by_a_related_one() {
    let mut s = figcraft_engine::Session::new();
    let a = NodeId(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap());
    let b = NodeId(s.execute("frame.create", &json!({"x": 200, "y": 0, "width": 100, "height": 100})).unwrap()["id"].as_u64().unwrap());
    let mut p = player_on(s.doc().unwrap().clone(), a);
    let ctx = egui::Context::default();
    let first = p.texture(&ctx, s.doc().unwrap(), a, 1.0, 0.0).expect("a frame is drawn").tex.id();

    let rev = p.rev;
    s.execute("node.set", &json!({"id": b.0, "props": {"opacity": 0.5}})).unwrap();
    p.sync(&Arc::new(s.doc().unwrap().clone()), 0.0);
    assert_ne!(p.rev, rev, "the edit is a new revision");
    let kept = p.texture(&ctx, s.doc().unwrap(), a, 1.0, 0.0).expect("a frame is drawn").tex.id();
    assert_eq!(kept, first, "an edit to a frame beside it keeps the texture");

    let rev = p.rev;
    s.execute("node.set", &json!({"id": a.0, "props": {"opacity": 0.5}})).unwrap();
    p.sync(&Arc::new(s.doc().unwrap().clone()), 0.0);
    assert_ne!(p.rev, rev, "the edit is a new revision");
    let replaced = p.texture(&ctx, s.doc().unwrap(), a, 1.0, 0.0).expect("a frame is drawn").tex.id();
    assert_ne!(replaced, first, "the frame's own edit replaces the texture");
}

/// Frame `A` (100 × 100 at the page's origin) filled by a rectangle whose shader runs `source`,
/// red to blue.
fn shaded(source: &str) -> (Document, NodeId) {
    use figcraft_doc::{Effect, EffectKind, Shader, ShaderPattern};
    let mut d = Document::new("shaders");
    let page = d.first_page().unwrap();
    let a = d.create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0).unwrap();
    let r = d.create(a, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    let n = d.get_mut(r).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("808080").unwrap())];
    let shader = Shader {
        pattern: ShaderPattern::Code,
        source: source.into(),
        color: Color::from_hex("FF0000").unwrap(),
        secondary: Color::from_hex("0000FF").unwrap(),
        ..Shader::default()
    };
    n.effects = vec![Effect { kind: EffectKind::Shader(shader), visible: true }];
    (d, a)
}

#[test]
fn a_shader_reading_time_moves_on_in_the_presenter_and_a_still_one_keeps_its_texture() {
    let ctx = egui::Context::default();
    for (source, moves) in [("fract(x + time)", true), ("fract(x)", false)] {
        let (d, a) = shaded(source);
        let mut p = player_on(d.clone(), a);
        let first = p.texture(&ctx, &d, a, 1.0, 0.0).expect("a frame is drawn").tex.id();
        let later = p.texture(&ctx, &d, a, 1.0, 0.25).expect("a frame is drawn").tex.id();
        assert_eq!(later != first, moves, "{source}");
        if moves {
            let n = p.uploaded.len();
            assert!(p.uploaded[n - 1].1.pixels != p.uploaded[n - 2].1.pixels, "a quarter of a second on, the pattern has moved");
        }
    }
}

#[test]
fn a_shader_reading_the_pointer_follows_it_in_the_presenter() {
    // Blue within a quarter period (8 units) of the pointer.
    let (d, a) = shaded("1 - step(0.25, length(x - pointer.x, y - pointer.y))");
    let mut p = player_on(d.clone(), a);
    let ctx = egui::Context::default();
    let blue_at = |p: &Presenter, x: usize, y: usize| {
        let img = &p.uploaded.last().expect("an image").1;
        img.pixels[y * img.size[0] + x].b() > 200
    };
    p.pointers = vec![(a, Point::new(20.0, 80.0))];
    let first = p.texture(&ctx, &d, a, 1.0, 0.0).expect("a frame is drawn").tex.id();
    assert!(blue_at(&p, 20, 80) && !blue_at(&p, 80, 20));
    assert_eq!(p.texture(&ctx, &d, a, 1.0, 0.0).unwrap().tex.id(), first, "a still pointer keeps the picture");
    p.pointers = vec![(a, Point::new(80.0, 20.0))];
    p.texture(&ctx, &d, a, 1.0, 0.0).expect("a frame is drawn");
    assert!(blue_at(&p, 80, 20) && !blue_at(&p, 20, 80), "the shader follows the pointer");
}

/// Screens `A` and `B` (200 × 200), each filled by a rectangle named `Bg` whose shader reads
/// `time`, alike in everything else: a Smart Animate between them changes nothing but the shader.
fn shaded_pair() -> (figcraft_engine::Session, NodeId, NodeId) {
    let mut s = figcraft_engine::Session::new();
    let mut screen = |x: f64, name: &str| {
        let f = id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 200, "height": 200, "name": name})).unwrap());
        let props = json!({"name": "Bg", "fills": [{"type": "solid", "color": "#808080"}]});
        let r = id(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "parent": f, "props": props})).unwrap());
        let shader = json!({"type": "shader", "pattern": "code", "source": "fract(x + time)", "color": "#FF0000", "secondary": "#0000FF"});
        s.execute("effect.add", &json!({"ids": [r], "effect": shader})).unwrap();
        f
    };
    let (a, b) = (screen(0.0, "A"), screen(300.0, "B"));
    (s, a, b)
}

#[test]
fn a_shader_reading_time_plays_on_through_a_smart_animate() {
    let (s, a, b) = shaded_pair();
    let mut ui = Ui::new(s);
    ui.run("proto.present", json!({"start": a}));
    ui.frames(2, Vec::new);
    let p = ui.app.ui.present.as_mut().unwrap();
    p.anim_cost = Some(|_| 1.0);
    p.uploaded.clear();
    p.go(b, Transition::SmartAnimate, 1.0, Easing::Linear, ui.time + 1.0 / 60.0, true, false);
    for _ in 0..4 {
        ui.time += 0.1;
        ui.frame(vec![]);
    }
    let p = ui.app.ui.present.as_ref().unwrap();
    assert!(p.anim.is_some(), "still playing");
    let frames: Vec<&egui::ColorImage> = p.uploaded.iter().filter(|(id, _)| id.is_none()).map(|(_, img)| img).collect();
    assert!(frames.len() >= 3, "{} frames", frames.len());
    assert!(frames.windows(2).all(|w| w[0].pixels != w[1].pixels), "each frame of the transition shows the shader moved on");
}

#[test]
fn a_detail_rendering_slower_than_the_display_is_waited_for_while_a_shader_plays() {
    let (s, a, _) = shaded_pair();
    let mut doc = s.doc().unwrap().clone();
    // Tall enough to need a detail at twice the frame's size.
    doc.get_mut(a).unwrap().height = 9701.0;
    let ctx = egui::Context::default();
    let mut p = player_on(doc.clone(), a);
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go = std::sync::Mutex::new(go_rx);
    p.detail_worker = Some(super::detail::DetailWorker::with_render(&ctx, move |_| {
        let _ = go.lock().map(|rx| rx.recv());
        Some(egui::ColorImage::filled([1, 1], egui::Color32::WHITE))
    }));
    let (whole, view) = (figcraft_geom::Rect::new(0.0, 0.0, 200.0, 9701.0), figcraft_geom::Rect::new(0.0, 0.0, 200.0, 860.0));
    let ask = |p: &mut Presenter, now: f64| {
        p.detail_texture(&ctx, &doc, a, 2.0, whole, view, false, now);
        p.detail_asked.map(|asked| asked.seq)
    };
    let first = ask(&mut p, 0.0).expect("a detail is asked for");
    // The shader moves on every display frame while that render is still going.
    for k in 1..5 {
        assert_eq!(ask(&mut p, f64::from(k) / 60.0), Some(first), "the render in flight is waited for, not replaced");
    }
    go_tx.send(()).unwrap();
    p.settle_detail(&ctx);
    assert!(p.detail.is_some(), "it is shown");
    let next = ask(&mut p, 0.1).expect("a detail is asked for");
    assert!(next > first, "then the next one is asked for the time now");
    go_tx.send(()).unwrap();
}

fn shown_beside_pane(u: &Ui, frame: NodeId) -> bool {
    let ds = u.app.session.ds().unwrap();
    let r = ds.doc.world_bounds(frame).unwrap();
    let at = |x: f64, y: f64| {
        let (sx, sy) = ds.view.page_to_screen(x, y);
        u.app.canvas.rect.min + vec2(sx as f32, sy as f32)
    };
    let on_screen = Rect::from_min_max(at(r.x0, r.y0), at(r.x1, r.y1));
    u.app.canvas.rect.contains_rect(on_screen) && !super::chrome::overlaps(on_screen, u.pane())
}

fn click_pane(u: &mut Ui) {
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    u.frames(3, Vec::new);
}

/// With Follow on, a hotspot in the preview pane that leads to an off-screen frame selects that
/// frame in the editor and brings it into view beside the pane, keeping the way back; with it off
/// the canvas stays. Turning it on from the keyboard shows the screen reached already.
#[test]
fn preview_pane_follow_selects_and_shows_the_screen_reached() {
    use egui::accesskit::{Action, ActionRequest, Role, TreeId};
    let (mut u, a, b, card) = crate::present_tests::setup();
    u.run("node.set", json!({"id": b, "props": {"x": 9000, "y": 7000}}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("proto.preview", json!({}));
    u.frames(3, Vec::new);
    // Off (the default): the prototype moves on, the editor stays where it was.
    let view = u.app.session.ds().unwrap().view.clone();
    click_pane(&mut u);
    assert_eq!(u.preview()["current"], json!(b));
    assert_eq!(u.app.session.selection(), vec![card]);
    assert_eq!(u.app.session.ds().unwrap().view, view);
    assert!(!shown_beside_pane(&u, b), "B starts off-screen");
    // Turned on from the keyboard (the button keeps the focus): B, reached already, is shown.
    u.ctx.enable_accesskit();
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let (follow, _) =
        tree.nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("Follow on the canvas")).expect("the Follow button");
    let focus = ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: *follow, data: None };
    u.frame(vec![egui::Event::AccessKitActionRequest(focus)]);
    let enter = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    u.frame(vec![enter(true), enter(false)]);
    u.frames(2, Vec::new);
    assert!(u.app.ui.preview.as_ref().unwrap().follow);
    assert_eq!(u.app.session.selection(), vec![b]);
    assert!(shown_beside_pane(&u, b));
    assert_eq!(u.preview()["history"], json!([a]), "playback keeps the way back");
    // On: the same connection played again selects B and shows it beside the pane, not behind it.
    let now = u.time;
    u.app.ui.preview.as_mut().unwrap().player.restart(a, now);
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.selection(), vec![a], "the restarted screen is followed too");
    click_pane(&mut u);
    assert_eq!(u.preview()["current"], json!(b), "not restarted by the editor's new selection");
    assert_eq!(u.preview()["history"], json!([a]));
    assert_eq!(u.app.session.selection(), vec![b]);
    assert!(shown_beside_pane(&u, b));
}

/// Where page rectangle `b` lands on screen when followed beside `pane` on `canvas`, with `top` and
/// `bottom` kept clear.
fn followed_on_screen(canvas: Rect, pane: Rect, top: f32, bottom: f32, b: figcraft_geom::Rect) -> Option<Rect> {
    use super::chrome::{beside_pane, fit_in};
    let free = beside_pane(canvas, pane, top, bottom, b)?;
    let mut view = figcraft_engine::ViewState { vw: f64::from(canvas.width()), vh: f64::from(canvas.height()), ..Default::default() };
    (view.zoom, view.cx, view.cy) = fit_in(&view, b, free);
    let at = |x: f64, y: f64| {
        let (sx, sy) = view.page_to_screen(x, y);
        canvas.min + vec2(sx as f32, sy as f32)
    };
    Some(Rect::from_min_max(at(b.x0, b.y0), at(b.x1, b.y1)))
}

/// The screen followed goes in the strip beside the floating pane that shows it largest, clear of
/// the pane, Focus view's bar and the bottom toolbar, also where that strip is narrow.
#[test]
fn the_screen_followed_is_fitted_beside_the_pane() {
    use super::chrome::{beside_pane, overlaps};
    let phone = figcraft_geom::Rect::new(9000.0, 7000.0, 9393.0, 7852.0);
    // A wide canvas: the free side left of the pane, whose edge it shares.
    let canvas = Rect::from_min_size(pos2(240.0, 40.0), vec2(960.0, 800.0));
    let pane = Rect::from_min_size(pos2(860.0, 56.0), vec2(320.0, 600.0));
    let shown = followed_on_screen(canvas, pane, 56.0, 60.0, phone).unwrap();
    assert!(canvas.contains_rect(shown) && !overlaps(shown, pane), "{shown:?}");
    assert!(shown.min.y >= canvas.min.y + 56.0 && shown.max.y <= canvas.max.y - 60.0, "clear of the bars: {shown:?}");
    assert!(shown.max.x <= pane.min.x, "left of the pane: {shown:?}");
    // A compact canvas with the pane in the middle over its whole height: 90 points each side still
    // show a narrow screen, uncovered.
    let compact = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 700.0));
    let middle = Rect::from_center_size(compact.center(), vec2(320.0, 720.0));
    let narrow = figcraft_geom::Rect::new(9000.0, 7000.0, 9060.0, 7400.0);
    let shown = followed_on_screen(compact, middle, 0.0, 0.0, narrow).unwrap();
    assert!(compact.contains_rect(shown) && !overlaps(shown, middle), "{shown:?}");
    // A very wide screen beside a pane at the top: the low strip under the pane holds it at the
    // smallest zoom, the wider-looking strip left of it doesn't.
    let short = Rect::from_min_size(pos2(0.0, 0.0), vec2(500.0, 640.0));
    let top = Rect::from_min_size(pos2(176.0, 0.0), vec2(320.0, 600.0));
    let banner = figcraft_geom::Rect::new(0.0, 0.0, 9000.0, 1950.0);
    let shown = followed_on_screen(short, top, 0.0, 0.0, banner).unwrap();
    assert!(short.contains_rect(shown) && !overlaps(shown, top), "{shown:?}");
    // A pane off the canvas leaves the whole of it; one covering it leaves no strip.
    assert!(beside_pane(canvas, pane.translate(vec2(2000.0, 0.0)), 0.0, 0.0, phone).is_none());
    assert!(beside_pane(canvas, canvas.expand(10.0), 0.0, 0.0, phone).is_none());
}

/// Following a screen while Dev Mode's Focus view shows another frame of the page moves the focus
/// to the screen reached, so the canvas draws it.
#[test]
fn preview_pane_follow_moves_the_focus_view_to_the_screen_reached() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("dev.focus", json!({"id": a}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.frames(2, Vec::new);
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["current"], json!(b));
    let ds = u.app.session.ds().unwrap();
    assert_eq!((ds.focused(), ds.selection.clone()), (Some(b), vec![b]));
}

#[test]
fn preview_pane_follow_makes_room_when_the_pane_covers_the_canvas() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.size = vec2(820.0, 540.0);
    u.run("node.set", json!({"id": b, "props": {"x": 9000, "y": 7000, "width": 1920}}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.frames(3, Vec::new);

    let screen = Rect::from_min_size(egui::Pos2::ZERO, u.size);
    let canvas = u.app.canvas.rect;
    for left in [screen.left(), canvas.left() + 4.0] {
        let cover = Rect::from_min_max(pos2(left, screen.top()), screen.max);
        u.time += 1.0 / 60.0;
        let _ = u.ctx.run_ui(egui::RawInput { time: Some(u.time), screen_rect: Some(screen), ..Default::default() }, |ui| {
            egui::Window::new("Preview").id(pane_id()).title_bar(false).fixed_rect(cover).show(ui.ctx(), |ui| {
                ui.allocate_space(ui.available_size());
            });
        });
        u.frames(3, Vec::new);
        assert_eq!(u.pane().intersect(canvas), cover.intersect(canvas));
        click_pane(&mut u);
        assert_eq!(u.app.session.selection(), vec![b]);
        assert!(shown_beside_pane(&u, b));
        assert_eq!(u.preview()["history"], json!([a]));
        u.app.ui.preview.as_mut().unwrap().player.back(u.time);
        u.frames(2, Vec::new);
        assert_eq!(u.app.session.selection(), vec![a]);
    }
}

#[test]
fn preview_pane_follow_reveals_the_saved_screen_while_live_focus_is_suspended() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.run("node.set", json!({"ids": [a, b], "props": {"devStatus": "readyForDev"}}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("file.saveVersion", json!({"name": "Both screens"}));
    u.run("dev.focus", json!({"id": a}));
    u.run("version.preview", json!({"index": 0}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.frames(3, Vec::new);
    click_pane(&mut u);
    assert_eq!(u.app.session.selection(), vec![b]);
    assert!(shown_beside_pane(&u, b));
    u.run("version.exitPreview", json!({}));
    assert_eq!(u.app.session.ds().unwrap().focused(), Some(a));
}

/// Automation turns following on and off in the open pane (`ui.set {previewFollow}`) and reads it
/// (`ui.inspect` → `preview.follow`); turned on, the screen on now is shown in the editor.
#[test]
fn preview_pane_follow_is_set_and_read_through_automation() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("proto.preview", json!({"follow": true}));
    assert_eq!(u.preview()["follow"], json!(true));
    assert_eq!(u.app.session.selection(), vec![a], "opened following: the screen on now is shown");
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"previewFollow": false})).unwrap();
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["follow"], json!(false));
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["current"], json!(b));
    assert_eq!(u.app.session.selection(), vec![a], "off: the editor stays");
    crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"previewFollow": true})).unwrap();
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["follow"], json!(true));
    assert_eq!(u.app.session.selection(), vec![b], "on: the screen reached is shown");
    assert_eq!(u.preview()["history"], json!([a]));
}

/// Following turned on while text is being typed shows the screen on now once the typing ends,
/// also when it is turned on a second time meanwhile. The text is in A, so the editor's frame is
/// the one the preview shows throughout: only the waiting reveal shows it.
#[test]
fn preview_pane_follow_turned_on_twice_while_typing_still_shows_the_screen() {
    let (mut u, a, _, _) = crate::present_tests::setup();
    let note = id(&u.run("text.create", json!({"text": "Note", "x": 20, "y": 300, "parent": a})));
    u.run("select.set", json!({"ids": [note]}));
    u.run("proto.preview", json!({"start": a}));
    u.run("view.set", json!({"cx": 20000, "cy": 20000}));
    u.run("text.edit.begin", json!({"id": note}));
    let ctx = u.ctx.clone();
    for _ in 0..2 {
        crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"previewFollow": true})).unwrap();
        u.frames(2, Vec::new);
    }
    assert_eq!(u.app.session.selection(), vec![note], "not while typing");
    u.run("text.edit.end", json!({}));
    u.frames(2, Vec::new);
    let ds = u.app.session.ds().unwrap();
    assert_eq!(ds.selection, vec![a]);
    let c = ds.doc.world_bounds(a).unwrap().center();
    let (x, y) = ds.view.page_to_screen(c.x, c.y);
    assert!((0.0..ds.view.vw).contains(&x) && (0.0..ds.view.vh).contains(&y), "A is shown: {x}, {y}");
}

/// The screen followed is fitted again once the Design panel the new selection opens has narrowed
/// the canvas (the interface minimized, nothing selected before): it stays whole on the canvas and
/// clear of the pane.
#[test]
fn preview_pane_follow_fits_the_screen_after_the_design_panel_opens() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    // Very wide: shown largest in the strip under the pane, across the whole canvas.
    u.run("node.set", json!({"id": b, "props": {"x": 20000, "y": 0, "width": 9000, "height": 300}}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("view.minimize", json!({"on": true}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.run("select.set", json!({"ids": []}));
    u.frames(3, Vec::new);
    let before = u.app.canvas.rect;
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    u.frames(3, Vec::new);
    assert_eq!(u.preview()["current"], json!(b));
    assert_eq!(u.preview()["history"], json!([a]), "playback keeps the way back");
    let canvas = u.app.canvas.rect;
    assert!(canvas.width() < before.width(), "the Design panel opened: {before:?} → {canvas:?}");
    let ds = u.app.session.ds().unwrap();
    let r = ds.doc.world_bounds(b).unwrap();
    let on = |x: f64, y: f64| {
        let (sx, sy) = ds.view.page_to_screen(x, y);
        canvas.min + vec2(sx as f32, sy as f32)
    };
    let shown = Rect::from_min_max(on(r.x0, r.y0), on(r.x1, r.y1));
    assert!(canvas.contains_rect(shown) && !super::chrome::overlaps(shown, u.pane()), "{shown:?} in {canvas:?}");
}

/// Another page opened right after a screen is followed keeps its own view: the fit for the screen
/// stops when the editor leaves it, while the preview keeps the screen and the way back.
#[test]
fn preview_pane_follow_leaves_a_page_switched_to_where_it_is() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.run("node.set", json!({"id": b, "props": {"x": 9000, "y": 7000}}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}}));
    u.run("view.minimize", json!({"on": true}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.frames(3, Vec::new);
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    for _ in 0..3 {
        if u.app.session.selection() == vec![b] {
            break;
        }
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.selection(), vec![b], "followed");
    // Before the next layout: the new page has nothing selected, so the canvas widens.
    u.app.run("page.add", json!({}));
    u.frames(3, Vec::new);
    assert_eq!(u.preview()["current"], json!(b));
    assert_eq!(u.preview()["history"], json!([a]));
    let ds = u.app.session.ds().unwrap();
    let away = ds.doc.world_bounds(b).unwrap().center();
    assert!((ds.view.cx - away.x).abs() > 1000.0, "the new page keeps its own view: {}", ds.view.cx);
}

/// A timed step the prototype takes on its own, with no input, is followed on the next repaint:
/// the frame that changes the editor asks for another one at once.
#[test]
fn preview_pane_follow_asks_for_a_repaint_after_a_timed_step() {
    let (mut u, a, b, _) = crate::present_tests::setup();
    u.run("node.set", json!({"id": b, "props": {"x": 9000, "y": 7000}}));
    let delay = json!({"id": a, "trigger": {"type": "afterDelay", "ms": 50}, "action": {"type": "navigate", "dest": b}, "transition": {"type": "instant"}, "durationMs": 0});
    u.run("proto.interaction.add", delay);
    u.run("proto.preview", json!({"start": a, "follow": true}));
    for _ in 0..60 {
        let out = u.frame_output(Vec::new());
        if u.app.session.selection() == vec![b] {
            let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay);
            assert_eq!(delay, Some(std::time::Duration::ZERO), "the editor draws B at once");
            return;
        }
    }
    panic!("B was never followed");
}

/// Following a connection to another page turns pages as the page list does: the page left keeps
/// the view it had for when it is opened again.
#[test]
fn preview_pane_follow_across_pages_keeps_the_page_left_at_its_view() {
    let (mut u, a, _, _) = crate::present_tests::setup();
    u.run("page.add", json!({}));
    let c = id(&u.run("node.create", json!({"type": "frame", "name": "C", "x": 0, "y": 0, "width": 393, "height": 852})));
    u.run("page.select", json!({"index": 0}));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": c}}));
    u.run("proto.preview", json!({"start": a, "follow": true}));
    u.frames(3, Vec::new);
    u.run("view.set", json!({"cx": 1234, "cy": 567, "zoom": 0.5}));
    let left = u.app.session.ds().unwrap().view.clone();
    let at = u.pane().center();
    u.button(at, true);
    u.button(at, false);
    u.frames(3, Vec::new);
    assert_eq!(u.preview()["current"], json!(c));
    assert_eq!(u.app.session.selection(), vec![c], "followed onto its page");
    u.run("page.select", json!({"index": 0}));
    let back = &u.app.session.ds().unwrap().view;
    assert_eq!((back.cx, back.cy, back.zoom), (left.cx, left.cy, left.zoom));
}

/// Drag the card 30 points within A and hold it there until playback reaches off-screen B.
fn hold_drag_through_navigation(u: &mut Ui, a: NodeId, b: NodeId, card: NodeId) -> egui::Pos2 {
    u.run("node.set", json!({"id": b, "props": {"x": 9000, "y": 7000}}));
    let delay = json!({"id": a, "trigger": {"type": "afterDelay", "ms": 100}, "action": {"type": "navigate", "dest": b}, "transition": {"type": "instant"}, "durationMs": 0});
    u.run("proto.interaction.add", delay);
    u.run("proto.preview", json!({"start": a}));
    // Following, with the card (in A, the screen on now) still the selection to drag.
    u.app.ui.preview.as_mut().unwrap().follow = true;
    u.run("view.set", json!({"cx": 120, "cy": 150, "zoom": 1}));
    u.frames(2, Vec::new);
    let before = u.app.session.doc().unwrap().world_bounds(card).unwrap();
    let (sx, sy) = u.app.session.ds().unwrap().view.page_to_screen(before.center().x, before.center().y);
    let from = u.app.canvas.rect.min + vec2(sx as f32, sy as f32);
    let to = from + vec2(30.0, 0.0);
    u.button(from, true);
    u.frame(vec![egui::Event::PointerMoved(from + vec2(15.0, 0.0))]);
    // Held still on `to` while the prototype steps to B.
    for _ in 0..20 {
        u.frame(vec![egui::Event::PointerMoved(to)]);
    }
    assert_eq!(u.preview()["current"], json!(b), "the timed step ran");
    assert_eq!(u.app.session.selection(), vec![card], "not during the drag");
    to
}

#[test]
fn preview_pane_follow_waits_for_a_layer_drag_to_end() {
    let (mut u, a, b, card) = crate::present_tests::setup();
    let before = u.app.session.doc().unwrap().world_bounds(card).unwrap();
    let to = hold_drag_through_navigation(&mut u, a, b, card);
    u.button(to, false);
    u.frames(3, Vec::new);
    let after = u.app.session.doc().unwrap().world_bounds(card).unwrap();
    assert!((after.x0 - before.x0 - 30.0).abs() < 1.0 && (after.y0 - before.y0).abs() < 1.0, "{before:?} → {after:?}");
    assert_eq!(u.app.session.selection(), vec![b], "shown once the drag ended");
    assert_eq!(u.preview()["history"], json!([a]));
}

#[test]
fn preview_pane_follow_keeps_navigation_when_a_drag_reparents_the_layer() {
    let (mut u, a, b, card) = crate::present_tests::setup();
    let c = id(&u.run("frame.create", json!({"x": -240, "y": 50, "width": 220, "height": 200, "props": {"layout": "vertical"}})));
    u.run("select.set", json!({"ids": [card]}));
    hold_drag_through_navigation(&mut u, a, b, card);

    let ds = u.app.session.ds().unwrap();
    let center = ds.doc.world_bounds(c).unwrap().center();
    let (x, y) = ds.view.page_to_screen(center.x, center.y);
    let drop_at = u.app.canvas.rect.min + vec2(x as f32, y as f32);
    u.frame(vec![egui::Event::PointerMoved(drop_at)]);
    assert_eq!(u.app.session.doc().unwrap().node(card).unwrap().parent, Some(c));
    assert_eq!(u.app.session.selection(), vec![card]);
    assert_eq!(u.preview()["current"], json!(b));
    u.button(drop_at, false);
    u.frames(3, Vec::new);
    let ds = u.app.session.ds().unwrap();
    assert_eq!(ds.doc.node(card).unwrap().parent, Some(c));
    assert_eq!(ds.selection, vec![b]);
    let center = ds.doc.world_bounds(b).unwrap().center();
    let (x, y) = ds.view.page_to_screen(center.x, center.y);
    assert!(u.app.canvas.rect.contains(u.app.canvas.rect.min + vec2(x as f32, y as f32)));
    assert_eq!(u.preview()["history"], json!([a]));
    u.app.ui.preview.as_mut().unwrap().player.back(u.time);
    u.frame(vec![]);
    assert_eq!(u.preview()["current"], json!(a));
    assert_eq!(u.app.session.selection(), vec![a]);
}

/// A device change the file refuses (an earlier version is on the canvas) toasts the engine's
/// refusal as the UI language reads it; the notifications keep the engine's English.
#[test]
fn a_refused_device_change_toasts_the_refusal_in_the_ui_language() {
    let mut session = figcraft_engine::Session::new();
    let frame = id(&session.execute("node.create", &json!({"type": "frame", "width": 894, "height": 844})).unwrap());
    session.execute("file.saveVersion", &json!({"name": "Before"})).unwrap();
    let mut ui = Ui::new(session);
    ui.run("version.preview", json!({"index": 0}));
    ui.run("proto.present", json!({"start": frame}));
    let err = ui.app.session.execute("proto.settings", &json!({"device": "iPhone 17", "responsive": true})).unwrap_err();
    assert!(err.refusal().is_some(), "{err}");

    let mut presenter = ui.app.ui.present.take().unwrap();
    choose_device(&mut ui.app, &mut presenter, "iPhone 17");
    assert_eq!(ui.app.ui.toast.as_ref().map(|t| t.0.clone()), Some(crate::i18n::engine_error(&err)));
    assert_eq!(ui.app.inspect()["notices"]["items"][0]["text"], json!(err.to_string()));
}
