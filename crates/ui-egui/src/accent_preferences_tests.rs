//! Preferences ▸ Accent color (#1776), used the way a person does: a preset picked by its name, a
//! hex colour typed in the field, something that isn't a colour refused, and Green back to the
//! default.

use egui::{Event, Key, Modifiers, Shape};

use crate::live_tests::{Harness, text_center, texts};

/// Preferences open, scrolled until the accent's hex field shows whole.
fn preferences(h: &mut Harness) -> Vec<Shape> {
    h.preferences_showing("Accent color (hex)")
}

fn picker_button(h: &mut Harness, label: &str) -> egui::Pos2 {
    let tree = h.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    let bounds = tree
        .nodes
        .iter()
        .find_map(|(_, n)| if n.role() == egui::accesskit::Role::ColorWell && n.label() == Some(label) { n.bounds() } else { None })
        .expect("color picker button");
    egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
}

fn picker_gradient(h: &mut Harness) -> egui::Rect {
    let shapes = h.frames(3);
    shapes
        .iter()
        .find_map(|s| match s {
            Shape::Rect(r) if r.brush.is_some() && (r.rect.width() - r.rect.height()).abs() < 1.0 && r.rect.width() > 100.0 => Some(r.rect),
            _ => None,
        })
        .expect("saturation and brightness picker")
}

#[test]
fn the_accent_picker_updates_the_hex_field() {
    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    preferences(&mut h);
    let button = picker_button(&mut h, "Accent color");
    h.click(button);
    let gradient = picker_gradient(&mut h);
    h.click(gradient.center());
    let shapes = h.frames(3);
    assert!(!h.app.session.prefs.accent.is_empty());
    assert!(crate::live_tests::has_text(&shapes, &h.app.session.prefs.accent));
}

#[test]
fn foreground_stays_automatic_until_a_color_is_chosen() {
    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    h.app.session.execute("pref.accentColor", &serde_json::json!({"color": "#00C800"})).unwrap();
    h.preferences_showing("Automatic");
    let button = picker_button(&mut h, "Share and tool color");
    h.click(button);
    picker_gradient(&mut h);
    h.click(button);
    h.frames(3);
    assert!(h.app.session.prefs.tool_foreground.is_empty(), "opening and dismissing the picker keeps Automatic");

    h.click(button);
    let gradient = picker_gradient(&mut h);
    h.click(gradient.center());
    h.click(button);
    let shapes = h.frames(3);
    let saved = &h.app.session.prefs.tool_foreground;
    assert!(!saved.is_empty() && saved != "#003200", "the chosen color replaces Automatic");
    h.click(text_center(&shapes, "Automatic"));
    h.frames(3);
    assert!(h.app.session.prefs.tool_foreground.is_empty());
}

fn text_ink(shapes: &[Shape], label: &str) -> egui::Color32 {
    shapes
        .iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == label => Some(t.galley.job.sections[0].format.color),
            _ => None,
        })
        .unwrap()
}

#[test]
fn the_profile_initials_read_on_the_accent_circle() {
    let (mut h, _) = Harness::new();
    h.app.session.prefs.user_name = "Ada Finch".into();
    for accent in ["", "#EEEEEE", "#123456"] {
        if !accent.is_empty() {
            h.app.session.execute("pref.accentColor", &serde_json::json!({"color": accent})).unwrap();
        }
        let shapes = h.frames(3);
        let center = text_center(&shapes, "AF");
        let fill = crate::theme::accent_color(accent);
        assert!(shapes.iter().any(|s| matches!(s, Shape::Circle(c) if c.center.distance(center) < 2.0 && c.fill == fill)));
        assert!(crate::theme::ratio(text_ink(&shapes, "AF"), fill) >= 4.5);
    }
}

#[test]
fn share_and_the_active_tool_keep_readable_ink_as_the_accent_changes() {
    let (mut h, _) = Harness::new();
    h.app.session.execute("pref.accentColor", &serde_json::json!({"color": "#123456"})).unwrap();
    h.app.session.execute("pref.toolForeground", &serde_json::json!({"color": "#FEBADA"})).unwrap();
    let shapes = h.frames(3);
    let ink = crate::theme::accent_color("#FEBADA");
    assert_eq!(text_ink(&shapes, "Share"), ink);
    let glyph = shapes
        .iter()
        .find_map(|s| match s {
            Shape::Mesh(m) if m.vertices.iter().any(|v| v.color == ink) => Some(m.calc_bounds()),
            _ => None,
        })
        .expect("the active Move tool glyph");
    for accent in ["#FEBADA", "#FFBBDD", "#123456"] {
        h.app.session.execute("pref.accentColor", &serde_json::json!({"color": accent})).unwrap();
        let shapes = h.frames(3);
        let fill = crate::theme::accent_color(accent);
        let shown = text_ink(&shapes, "Share");
        assert!(crate::theme::ratio(shown, fill) >= 4.5);
        assert!(shapes.iter().any(|s| matches!(s, Shape::Mesh(m) if m.calc_bounds() == glyph && m.vertices.iter().any(|v| v.color == shown))));
        assert_eq!(h.app.session.prefs.tool_foreground, "#FEBADA");
        if accent == "#123456" {
            assert_eq!(shown, ink);
        }
    }
    h.app.session.execute("pref.toolForeground", &serde_json::json!({"color": "auto"})).unwrap();
    assert_eq!(text_ink(&h.frames(3), "Share"), crate::theme::Tokens::get(&h.ctx).accent_on);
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
