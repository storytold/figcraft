//! Preferences ▸ Accent color (#1776), used the way a person does: a preset picked by its name, a
//! hex colour typed in the field, something that isn't a colour refused, and Green back to the
//! default.

use egui::{Event, Key, Modifiers, Shape};

use crate::live_tests::{Harness, text_center, texts};

/// Preferences open, scrolled down a step at a time until the accent's hex field shows whole (the
/// dialog scrolls once it is taller than the window).
fn preferences(h: &mut Harness) -> Vec<Shape> {
    h.app.ui.preferences = true;
    let mut shapes = h.frames(3);
    let over = text_center(&shapes, "Keep tool selected after use");
    let bottom = h.ctx.content_rect().max.y - 40.0;
    for _ in 0..40 {
        if texts(&shapes).iter().any(|(t, p, size)| t == "Accent color (hex)" && p.y + size.y < bottom) {
            break;
        }
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        };
        h.frame(vec![Event::PointerMoved(over), wheel]);
        shapes = h.frames(5);
    }
    shapes
}

#[test]
fn the_accent_picker_updates_the_hex_field() {
    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    preferences(&mut h);
    let tree = h.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let bounds = tree
        .nodes
        .iter()
        .find_map(|(_, n)| if n.role() == egui::accesskit::Role::ColorWell && n.label() == Some("Accent color") { n.bounds() } else { None })
        .expect("accent picker");
    h.click(egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32));
    let shapes = h.frames(3);
    let gradient = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.brush.is_some() && (r.rect.width() - r.rect.height()).abs() < 1.0 && r.rect.width() > 100.0 => Some(r.rect),
            _ => None,
        })
        .expect("saturation and brightness picker");
    h.click(gradient.center());
    let shapes = h.frames(3);
    assert!(!h.app.session.prefs.accent.is_empty());
    assert!(crate::live_tests::has_text(&shapes, &h.app.session.prefs.accent));
}

#[test]
fn the_profile_circle_and_share_label_follow_the_preferences() {
    let (mut h, _) = Harness::new();
    h.app.session.prefs.user_name = "Ada Finch".into();
    h.app.session.execute("pref.accentColor", &serde_json::json!({"color": "#123456"})).unwrap();
    h.app.session.execute("pref.toolForeground", &serde_json::json!({"color": "#FEBADA"})).unwrap();
    let shapes = h.frames(3);
    let center = text_center(&shapes, "AF");
    assert!(shapes.iter().any(|s| matches!(s, Shape::Circle(c)
        if c.center.distance(center) < 2.0 && c.fill == crate::theme::accent_color("#123456"))));
    let share_ink = |shapes: &[Shape]| {
        shapes.iter().find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == "Share" => Some(t.galley.job.sections[0].format.color),
            _ => None,
        })
    };
    let ink = crate::theme::accent_color("#FEBADA");
    assert_eq!(share_ink(&shapes), Some(ink));
    assert!(shapes.iter().any(|s| matches!(s, Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == ink))), "the active Move tool glyph");
    h.app.session.execute("pref.toolForeground", &serde_json::json!({"color": "auto"})).unwrap();
    assert_eq!(share_ink(&h.frames(3)), Some(crate::theme::Tokens::get(&h.ctx).accent_on));
}

/// Type `text` in the hex field (it shows `shown`) and press Enter.
fn type_hex(h: &mut Harness, shown: &str, text: &str) -> Vec<Shape> {
    let shapes = h.frames(1);
    h.click(text_center(&shapes, shown));
    h.frame(vec![Event::Text(text.into())]);
    h.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    h.frames(3)
}

fn accent(h: &Harness) -> String {
    h.app.session.prefs.accent.clone()
}

// The presets and the hex field stay inside the dialog's 360 pt width, at the usual interface size
// and at twice it.
#[test]
fn the_accent_controls_fit_the_preferences_width() {
    for scale in [1.0, 2.0] {
        let (mut h, _) = Harness::new();
        h.app.session.execute("pref.uiScale", &serde_json::json!({"scale": scale})).unwrap();
        let shapes = preferences(&mut h);
        let all = texts(&shapes);
        let at = |s: &str| all.iter().find(|(t, _, _)| t == s).unwrap_or_else(|| panic!("{s} at {scale}x")).clone();
        let left = at("Accent color").1.x;
        for s in ["Green", "Blue", "Purple", "Orange", "Accent color (hex)", figcraft_engine::DEFAULT_ACCENT] {
            let (_, p, size) = at(s);
            assert!(p.x >= left - 0.5 && p.x + size.x <= left + 360.5, "{s} at {scale}x runs out of the dialog: {p:?} {size:?}");
        }
    }
}

#[test]
fn the_accent_is_picked_typed_refused_and_reset_in_preferences() {
    let (mut h, _) = Harness::new();
    let shapes = preferences(&mut h);
    assert!(accent(&h).is_empty(), "the built-in green to start with");
    assert!(texts(&shapes).iter().any(|(t, _, _)| t == figcraft_engine::DEFAULT_ACCENT), "the field shows the green in force");

    // A preset by its name.
    h.click(text_center(&shapes, "Blue"));
    h.frames(3);
    assert_eq!(accent(&h), "#0D99FF");
    assert_eq!(crate::theme::Tokens::get(&h.ctx).accent, egui::Color32::from_rgb(0x0D, 0x99, 0xFF), "the interface takes it at once");

    // A hex colour typed in the field.
    type_hex(&mut h, "#0D99FF", "#C0FFEE");
    assert_eq!(accent(&h), "#C0FFEE");

    // Not a colour: refused, the accent kept, and the field shows it again.
    let shapes = type_hex(&mut h, "#C0FFEE", "teal");
    assert_eq!(accent(&h), "#C0FFEE", "what isn't a colour changes nothing");
    assert!(texts(&shapes).iter().any(|(t, _, _)| t == "#C0FFEE"), "the field shows the accent in force");

    // Green: back to the default, which nothing is saved for (once the refusal's note, shown over
    // the bottom of the window, is gone).
    h.skip(crate::clock::TOAST_SECS + 1.0);
    let shapes = h.frames(3);
    h.click(text_center(&shapes, "Green"));
    h.frames(3);
    assert!(accent(&h).is_empty(), "the default is not saved");
    assert_eq!(crate::theme::Tokens::get(&h.ctx).accent, crate::theme::BRAND);
}

// A preset clicked while a hex colour is half typed: the edit ends in the same frame, and the
// click, not the unfinished text, decides the accent.
#[test]
fn a_preset_clicked_while_the_hex_field_is_being_edited_wins() {
    let (mut h, _) = Harness::new();
    let shapes = preferences(&mut h);
    h.click(text_center(&shapes, figcraft_engine::DEFAULT_ACCENT));
    h.frame(vec![Event::Text("#123456".into())]);
    let p = text_center(&shapes, "Purple");
    let button = |pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    h.frame(vec![Event::PointerMoved(p), button(true), button(false)]);
    h.frames(3);
    assert_eq!(accent(&h), "#9747FF", "the clicked preset, not the half-typed hex");
}
