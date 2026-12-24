//! The Motion timeline's audio tracks, driven through egui headless: a sound file dropped on the
//! timeline becomes a track of the page where it was let go, its bar slides and trims with the
//! real hit test and drag, Delete removes it, and a build without sound says so on its row.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2};
use figcraft_doc::anim::motion::AudioTrack;
use figcraft_engine::Session;

use crate::devmode_tail_tests::DroppedBytes;
use crate::layers_drag_tests::Ui;

/// The timeline's body on the 1440×900 test screen, and its time scale on a 2 s timeline.
fn lane() -> (Rect, impl Fn(f32) -> f32) {
    let top = 900.0 - crate::motion::timeline::HEIGHT + 47.0;
    let body = Rect::from_min_max(pos2(0.0, top), pos2(1440.0, 900.0));
    let track_x = body.min.x + 297.0;
    let scale = (body.max.x - track_x - 9.5 - 16.0) / 2000.0;
    (body, move |t: f32| track_x + 9.5 + t * scale)
}

/// Nothing selected, Motion open: the page's audio rows are the only rows.
fn open(s: Session) -> Ui {
    let mut u = Ui::new(s);
    crate::motion::set_open(&mut u.app, true);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u
}

fn tracks(u: &Ui) -> Vec<AudioTrack> {
    let page = u.app.session.page().unwrap();
    figcraft_doc::anim::motion::audio_of(u.app.session.doc().unwrap().node(page).unwrap()).to_vec()
}

/// A 1 s sound file added at 0.
fn with_track() -> Ui {
    with_track_of(1000)
}

/// A sound file `ms` long added at 0.
fn with_track_of(ms: u32) -> Ui {
    use base64::Engine as _;
    let mut s = Session::new();
    let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(ms, 8000));
    s.execute("motion.audio", &serde_json::json!({"data": data, "name": "Tune.wav"})).unwrap();
    open(s)
}

/// The first audio row's bar.
fn bar(u: &Ui) -> Rect {
    let (body, x_of) = lane();
    let t = &tracks(u)[0];
    let cy = body.min.y + 8.0 + 12.0;
    Rect::from_min_max(pos2(x_of(t.start_ms as f32), cy - 11.0), pos2(x_of(t.end_ms() as f32), cy + 11.0))
}

fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    press_and_move(u, from, to);
    release(u, to);
}

fn press_and_move(u: &mut Ui, from: Pos2, to: Pos2) {
    u.frame(vec![Event::PointerMoved(from)]);
    u.frame(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    for i in 1..=6 {
        u.frame(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 6.0))]);
    }
}

fn release(u: &mut Ui, at: Pos2) {
    u.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
}

#[test]
fn a_sound_file_dropped_on_the_timeline_becomes_a_track_where_it_was_let_go() {
    let mut u = open(Session::new());
    let (body, x_of) = lane();
    let at = pos2(x_of(500.0), body.center().y);
    let file = std::sync::Arc::new(DroppedBytes("figcraft-motion-audio/Tune.wav".into(), figcraft_format::audio::test_wav(1000, 8000)));
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame_raw(RawInput { events: vec![Event::PointerMoved(at)], dropped_files: vec![file as egui::DroppedFileHandle], ..Default::default() });
    for _ in 0..4 {
        u.frame(vec![]);
    }
    let added = tracks(&u);
    assert_eq!(added.len(), 1, "one track");
    assert_eq!((added[0].name.as_str(), added[0].length_ms), ("Tune.wav", 1000));
    assert!(added[0].start_ms.abs_diff(500) <= 20, "it starts where it was let go: {}", added[0].start_ms);
    let page = u.app.session.page().unwrap();
    assert!(u.app.session.doc().unwrap().node(page).unwrap().children.is_empty(), "nothing went on the canvas");
}

#[test]
fn the_middle_slides_a_track_and_its_ends_trim_the_file() {
    let mut u = with_track();
    let before = tracks(&u)[0].clone();
    let r = bar(&u);
    drag(&mut u, r.center(), pos2(r.center().x + 100.0, r.center().y));
    let moved = tracks(&u)[0].clone();
    assert!(moved.start_ms > before.start_ms && moved.played_ms() == before.played_ms(), "{before:?} -> {moved:?}");

    let r = bar(&u);
    drag(&mut u, pos2(r.left() + 2.0, r.center().y), pos2(r.left() + 80.0, r.center().y));
    let trimmed = tracks(&u)[0].clone();
    assert!(trimmed.trim_in_ms > 0 && trimmed.end_ms() == moved.end_ms(), "the start trims, the end stays: {moved:?} -> {trimmed:?}");

    let r = bar(&u);
    drag(&mut u, pos2(r.right() - 2.0, r.center().y), pos2(r.right() - 60.0, r.center().y));
    let cut = tracks(&u)[0].clone();
    assert!(cut.trim_out_ms < trimmed.trim_out_ms && cut.start_ms == trimmed.start_ms, "the end trims, the start stays: {trimmed:?} -> {cut:?}");
}

/// A track slid past the timeline's end lengthens it, and the part grabbed stays under the
/// pointer, held still there, while the timeline grows.
#[test]
fn a_track_slid_past_the_end_follows_the_pointer_and_holds_still_with_it() {
    let mut u = with_track();
    u.ctx.enable_accesskit();
    let (_, x_of) = lane();
    let px_per_ms = x_of(1.0) - x_of(0.0);
    let r = bar(&u);
    let (from, to) = (r.center(), pos2(r.center().x + 600.0, r.center().y));
    press_and_move(&mut u, from, to);
    for _ in 0..6 {
        let shown = shown_bar(&mut u, vec![Event::PointerMoved(to)]);
        let centre = (shown.x0 + shown.x1) / 2.0;
        assert!((centre - f64::from(to.x)).abs() < 3.0, "the grabbed middle stays under the pointer: {centre} vs {}", to.x);
    }
    release(&mut u, to);
    let moved = tracks(&u)[0].clone();
    let expected = (600.0 / px_per_ms) as u32;
    assert!(moved.start_ms.abs_diff(expected) <= 20, "moved by the pointer: {} vs {expected}", moved.start_ms);
    let page = u.app.session.page().unwrap();
    let duration = u.app.session.doc().unwrap().timelines.get(&page).map_or(0, |t| t.duration_ms);
    assert!(duration >= moved.end_ms() && duration > 2000, "the timeline grew to hold it: {duration}");
}

/// Where the first track's bar is drawn in a frame of `events` (AccessKit must be on).
fn shown_bar(u: &mut Ui, events: Vec<Event>) -> egui::accesskit::Rect {
    let (_, x_of) = lane();
    let nodes = u.frame_output(events).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes
        .iter()
        .filter_map(|(_, n)| Some((n.label()?, n.bounds()?)))
        .find(|(label, b)| *label == "Tune.wav" && b.x0 > f64::from(x_of(0.0)) - 2.0)
        .map(|(_, b)| b)
        .expect("the track's bar")
}

/// A track drag whose row never sees the release (the timeline hidden first) still ends: the
/// timeline is drawn at its new length again, and the edit is one undo step.
#[test]
fn a_drag_the_timeline_lost_ends_and_the_timeline_rescales() {
    let mut u = with_track();
    u.ctx.enable_accesskit();
    let r = bar(&u);
    let to = pos2(r.center().x + 600.0, r.center().y);
    press_and_move(&mut u, r.center(), to);
    u.app.session.ds_mut().unwrap().view.ui_hidden = true;
    release(&mut u, to);
    u.app.session.ds_mut().unwrap().view.ui_hidden = false;
    assert!(u.app.ui.motion.audio_drag.is_none(), "the drag ended");
    let page = u.app.session.page().unwrap();
    let duration = u.app.session.doc().unwrap().timelines.get(&page).map_or(2000, |t| t.duration_ms);
    let track = tracks(&u)[0].clone();
    let shown = shown_bar(&mut u, vec![]);
    let (_, x_of) = lane();
    let scale = (x_of(1.0) - x_of(0.0)) * 2000.0 / duration as f32;
    let width = shown.x1 - shown.x0;
    assert!((width - f64::from(track.played_ms() as f32 * scale)).abs() < 2.0, "drawn at the new length: {width}");
    u.app.session.undo().unwrap();
    assert_eq!(tracks(&u)[0].start_ms, 0, "the move was one step");
}

/// A track too short for its two trim ends still has a middle to move it by.
#[test]
fn a_short_track_still_moves() {
    let mut u = with_track_of(20);
    let before = tracks(&u)[0].clone();
    let r = bar(&u);
    assert!(r.width() < 16.0, "narrower than two trim ends: {}", r.width());
    drag(&mut u, r.center(), pos2(r.center().x + 100.0, r.center().y));
    let moved = tracks(&u)[0].clone();
    assert!(moved.start_ms > before.start_ms, "{before:?} -> {moved:?}");
    assert_eq!((moved.trim_in_ms, moved.trim_out_ms), (before.trim_in_ms, before.trim_out_ms), "trims kept");
}

/// With the canvas holding the keyboard, as it does after a click on it, Delete still goes to the
/// timeline's pick instead of deleting the page's layers.
#[test]
fn delete_removes_the_picked_track() {
    let mut u = with_track();
    let r = bar(&u);
    u.frame(vec![Event::PointerMoved(r.center())]);
    u.frame(vec![Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    u.frame(vec![Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(tracks(&u).is_empty());
}

/// The sound stops in the very frame the timeline stops drawing: the interface hidden, or back home.
#[test]
fn the_sound_stops_when_the_timeline_goes_away() {
    let mut u = with_track();
    // Quiet, for a test machine with speakers.
    u.app.session.execute("motion.audioUpdate", &serde_json::json!({"id": tracks(&u)[0].id, "volume": 0})).unwrap();
    let play = |u: &mut Ui| {
        u.app.ui.motion.playing = true;
        u.frame(vec![]);
        assert!(u.app.ui.motion.sound.playing(), "plays with the preview");
    };
    play(&mut u);
    u.app.session.ds_mut().unwrap().view.ui_hidden = true;
    u.frame(vec![]);
    assert!(!u.app.ui.motion.sound.playing(), "stopped with the interface hidden");

    u.app.session.ds_mut().unwrap().view.ui_hidden = false;
    play(&mut u);
    u.app.ui.home = true;
    u.frame(vec![]);
    assert!(!u.app.ui.motion.sound.playing(), "stopped on the home screen");
}

/// Another window draws through `FigApp::frame` alone, its own state swapped in (the main window
/// wraps it in `FigApp::ui`): that frame too stops a timeline hidden there, at once.
#[test]
fn the_frame_another_window_draws_with_stops_the_sound() {
    let mut u = with_track();
    u.app.session.execute("motion.audioUpdate", &serde_json::json!({"id": tracks(&u)[0].id, "volume": 0})).unwrap();
    let window_frame = |u: &mut Ui| {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1440.0, 900.0))), ..Default::default() };
        let app = &mut u.app;
        let mut out = u.ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    u.app.ui.motion.playing = true;
    window_frame(&mut u);
    assert!(u.app.ui.motion.sound.playing(), "plays with the preview");
    u.app.session.ds_mut().unwrap().view.ui_hidden = true;
    window_frame(&mut u);
    assert!(!u.app.ui.motion.sound.playing(), "stopped with the interface hidden");
}

#[test]
fn a_track_says_when_it_is_silent_here() {
    let u = with_track();
    let silent = u.app.ui.motion.sound.silent_reason();
    // Only the Windows and macOS builds have a sound output; the rest say why the track is quiet.
    assert_eq!(silent.is_some(), !cfg!(any(windows, target_os = "macos")), "{silent:?}");
}

/// The light timeline's own colour as the accent: a track's bar, its waveform and its edge still
/// show on its row, picked or not, as a clip's bar does.
#[test]
fn a_track_shows_on_its_row_with_an_accent_the_colour_of_the_timeline() {
    use crate::theme::{Tokens, over, ratio};
    let mut u = with_track();
    u.app.session.execute("view.themeLight", &serde_json::json!({})).unwrap();
    u.frame(vec![]);
    let panel = Tokens::get(&u.ctx).panel;
    let hex = format!("#{:02X}{:02X}{:02X}", panel.r(), panel.g(), panel.b());
    u.app.session.execute("pref.accentColor", &serde_json::json!({"color": hex})).unwrap();
    // The file is decoded on a thread of its own: frames until its waveform can be drawn.
    for _ in 0..100 {
        u.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let r = bar(&u);
    // The bar's tint, edge and waveform as painted, and the row's ground under them.
    let look = |u: &mut Ui| {
        let out = u.frame_output(vec![]);
        let t = Tokens::get(&u.ctx);
        assert!(!t.dark && t.accent == panel, "the accent is the timeline's colour");
        let shapes = crate::live_tests::flat(&out.shapes);
        let row_bg = shapes.iter().find_map(|s| match s {
            egui::Shape::Rect(x) if x.rect.width() > 1000.0 && (x.rect.center().y - r.center().y).abs() < 2.0 && x.rect.height() < 30.0 => {
                Some(x.fill)
            }
            _ => None,
        });
        let ground = row_bg.map_or(t.panel, |c| over(c, t.panel));
        let near = |x: Rect| (x.center() - r.center()).length() < 2.0 && x.height() > 20.0 && x.width() < 1000.0;
        let fill = shapes.iter().find_map(|s| match s {
            egui::Shape::Rect(x) if near(x.rect) && x.fill.a() > 0 => Some(x.fill),
            _ => None,
        });
        let edge = shapes.iter().find_map(|s| match s {
            egui::Shape::Rect(x) if near(x.rect) && x.stroke.width > 0.0 => Some(x.stroke.color),
            _ => None,
        });
        let wave = shapes.iter().find_map(|s| match s {
            egui::Shape::LineSegment { points, stroke } if r.contains(points[0]) && r.contains(points[1]) => Some(stroke.color),
            _ => None,
        });
        (ground, fill.expect("the bar is filled"), edge.expect("the bar has an edge"), wave.expect("the waveform is drawn"), row_bg.is_some())
    };
    for picked in [false, true] {
        if picked {
            u.frame(vec![Event::PointerMoved(r.center())]);
            u.frame(vec![Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
            u.frame(vec![Event::PointerButton { pos: r.center(), button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
            u.frame(vec![Event::PointerMoved(pos2(5.0, 5.0))]);
        }
        let (ground, fill, edge, wave, painted) = look(&mut u);
        assert_eq!(painted, picked, "the picked track's row takes the selection tint");
        let bar_fill = over(fill, ground);
        assert!(ratio(bar_fill, ground) >= 1.2, "picked {picked}: the bar's tint shows on its row");
        assert!(ratio(edge, ground) >= 3.0, "picked {picked}: the bar's edge reads on its row");
        assert!(ratio(wave, bar_fill) >= 3.0, "picked {picked}: the waveform reads on the bar");
    }
}
