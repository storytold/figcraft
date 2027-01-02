//! Startup and system-theme changes through the real UI frame, before any settling frames.

use egui::{Context, RawInput, Theme};
use figcraft_engine::{Prefs, Session};
use serde_json::json;

use crate::{FigApp, NoServices, Services, theme::Tokens};

fn frame(ctx: &Context, app: &mut FigApp, system: Option<Theme>) {
    app.before_input_with_system_theme(ctx, system);
    let mut output = ctx.run_ui(RawInput { system_theme: system, ..Default::default() }, |ui| app.ui(ui));
    output.textures_delta.clear();
}

#[test]
fn fresh_app_uses_system_dark_theme_on_its_first_frame() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    frame(&ctx, &mut app, Some(Theme::Dark));
    assert!(app.ui.dark, "a first run must use the OS dark theme before drawing");
    assert_eq!(Tokens::get(&ctx), Tokens::dark());
    assert_eq!(app.session.prefs.theme, "system", "following the OS must remain a preference, not a saved snapshot");
}

#[test]
fn first_run_and_preferences_without_a_theme_follow_system_light() {
    for prefs in [Prefs::default(), serde_json::from_value(json!({"nudge_small": 2})).unwrap()] {
        let ctx = crate::framework::headless_context();
        let mut session = Session::empty();
        session.prefs = prefs;
        let mut app = FigApp::new(session, Box::new(NoServices));
        frame(&ctx, &mut app, Some(Theme::Light));
        assert_eq!(app.session.prefs.theme, "system");
        assert_eq!(Tokens::get(&ctx), Tokens::light());
    }
}

#[test]
fn saved_manual_themes_survive_startup_and_os_changes() {
    for (saved, expected) in [("light", Tokens::light()), ("dark", Tokens::dark())] {
        let ctx = crate::framework::headless_context();
        let mut session = Session::empty();
        session.prefs = serde_json::from_value(json!({"theme": saved})).unwrap();
        let mut app = FigApp::new(session, Box::new(NoServices));
        for system in [Theme::Dark, Theme::Light, Theme::Dark] {
            frame(&ctx, &mut app, Some(system));
            assert_eq!(Tokens::get(&ctx), expected);
            assert_eq!(app.session.prefs.theme, saved);
        }
    }
}

#[test]
fn returning_to_system_reads_the_os_not_the_previously_drawn_palette() {
    for (manual, os) in [("view.themeLight", Theme::Dark), ("view.themeDark", Theme::Light)] {
        let ctx = crate::framework::headless_context();
        let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
        app.session.execute(manual, &json!({})).unwrap();
        frame(&ctx, &mut app, Some(os));
        app.session.execute("view.themeSystem", &json!({})).unwrap();
        frame(&ctx, &mut app, Some(os));
        assert_eq!(app.ui.dark, os == Theme::Dark);
        assert_eq!(Tokens::get(&ctx).dark, os == Theme::Dark);
    }
}

#[test]
fn system_theme_changes_apply_in_the_same_frame() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    app.session.execute("view.themeSystem", &json!({})).unwrap();
    let mut value = 16.0_f64;
    for os in [Theme::Dark, Theme::Light, Theme::Dark] {
        let mut mode = None;
        let mut field_rect = egui::Rect::NOTHING;
        app.before_input_with_system_theme(&ctx, Some(os));
        let input = RawInput {
            system_theme: Some(os),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 200.0))),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.ui(ui);
            mode = Some(craft_ui::runtime::env::Env::of(ui).view().mode());
            egui::Area::new(egui::Id::unique("system_theme_probe_field"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(20.0, 20.0))
                .fade_in(false)
                .show(ui.ctx(), |ui| {
                    field_rect = crate::controls::number(ui, "Spacing", &mut value, 1.0..=100.0, 1.0).rect;
                });
        });
        output.textures_delta.clear();
        let dark = os == Theme::Dark;
        let expected_mode = if dark { craft_theme::Mode::Dark } else { craft_theme::Mode::Light };
        let expected_field = if dark { Tokens::dark().field } else { Tokens::light().field };
        let stale_field = if dark { Tokens::light().field } else { Tokens::dark().field };
        assert_eq!(Tokens::get(&ctx).dark, dark);
        assert_eq!(mode, Some(expected_mode), "framework mode must match {os:?} on the very same frame");
        let shapes = crate::live_tests::flat(&output.shapes);
        let fills: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) if r.rect.contains(field_rect.center()) && r.rect.height() <= 32.0 && r.fill != egui::Color32::TRANSPARENT => {
                    Some(r.fill)
                }
                _ => None,
            })
            .collect();
        assert!(fills.contains(&expected_field), "shared Craft field must paint {os:?} fill {expected_field:?} on the same frame, got {fills:?}");
        assert!(!fills.contains(&stale_field), "shared Craft field must not paint stale fill {stale_field:?} on {os:?} frame, got {fills:?}");
        assert_eq!(app.session.prefs.theme, "system");
    }
}

#[test]
fn unavailable_system_theme_uses_the_existing_light_fallback() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    app.session.execute("view.themeSystem", &json!({})).unwrap();
    frame(&ctx, &mut app, None);
    assert_eq!(Tokens::get(&ctx), Tokens::light());
}

/// Services whose colour scheme answer stands in for the platform's (winit gives no theme on Linux
/// and the BSDs, where the freedesktop colour scheme takes over).
struct Scheme(Option<bool>);
impl Services for Scheme {
    fn system_dark(&self) -> Option<bool> {
        self.0
    }
}

#[test]
fn without_a_system_theme_the_colour_scheme_services_decide() {
    for (dark, expected) in [(Some(true), Tokens::dark()), (Some(false), Tokens::light())] {
        let ctx = crate::framework::headless_context();
        let mut app = FigApp::new(Session::empty(), Box::new(Scheme(dark)));
        app.session.execute("view.themeSystem", &json!({})).unwrap();
        frame(&ctx, &mut app, None);
        assert_eq!(Tokens::get(&ctx), expected);
        assert_eq!(app.ui.dark, expected.dark);
    }
}

#[test]
fn the_os_theme_wins_over_the_colour_scheme_services() {
    for (os, scheme) in [(Theme::Light, Some(true)), (Theme::Dark, Some(false))] {
        let ctx = crate::framework::headless_context();
        let mut app = FigApp::new(Session::empty(), Box::new(Scheme(scheme)));
        app.session.execute("view.themeSystem", &json!({})).unwrap();
        frame(&ctx, &mut app, Some(os));
        assert_eq!(Tokens::get(&ctx).dark, os == Theme::Dark);
    }
}

#[test]
fn manual_themes_ignore_the_colour_scheme_services() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(Scheme(Some(false))));
    app.session.execute("view.themeDark", &json!({})).unwrap();
    frame(&ctx, &mut app, None);
    assert_eq!(Tokens::get(&ctx), Tokens::dark());
}

#[test]
fn the_accent_preference_recolours_both_themes_on_the_next_frame() {
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    for (theme, os) in [("view.themeLight", Theme::Light), ("view.themeDark", Theme::Dark)] {
        app.session.execute(theme, &json!({})).unwrap();
        app.session.execute("pref.accentColor", &json!({"color": "blue"})).unwrap();
        frame(&ctx, &mut app, Some(os));
        let blue = Tokens::get(&ctx);
        let builtin = if blue.dark { Tokens::dark() } else { Tokens::light() };
        assert_eq!(blue.accent, crate::theme::accent_color("#0D99FF"));
        assert_ne!(blue.accent_strong, builtin.accent_strong, "outlines and handles follow the accent");
        assert_ne!(blue.focus, builtin.focus, "the focus ring follows it");
        assert_ne!(ctx.global_style().visuals.selection.bg_fill, builtin.accent.gamma_multiply(0.3), "so does the text selection");
        app.session.execute("pref.accentColor", &json!({"color": "default"})).unwrap();
        frame(&ctx, &mut app, Some(os));
        assert_eq!(Tokens::get(&ctx), builtin, "back to the built-in green");
    }
}

/// Checks that the test graph enables egui's `default_fonts` and `monochrome_emoji_fonts`
/// features by asserting both a Latin and an emoji glyph are available.
#[test]
fn tests_have_the_explicit_default_and_monochrome_emoji_font_features() {
    // 0.37 egui has no default features, and kittest's own dev-features do not propagate to this
    // crate. The test graph must therefore enable `default_fonts` and `monochrome_emoji_fonts`
    // explicitly (Cargo.toml), or strict glyph tests would silently draw tofu.
    let ctx = crate::framework::headless_context();
    let mut app = FigApp::new(Session::empty(), Box::new(NoServices));
    frame(&ctx, &mut app, Some(Theme::Light));
    frame(&ctx, &mut app, Some(Theme::Light));
    ctx.fonts_mut(|f| {
        assert!(f.has_glyphs(&crate::theme::regular(11.0), "A"), "default Latin fallback");
        assert!(f.has_glyphs(&crate::theme::regular(11.0), "\u{1F600}"), "monochrome emoji fixture glyph");
    });
}

#[test]
fn appearance_choices_keep_their_names_and_apply_the_selected_theme_and_accent() {
    use crate::live_tests::{Harness, has_text, text_center};

    let (mut h, _) = Harness::new();
    let mut shapes = h.preferences_showing("Automatic");
    for (name, dark) in [("Dark", true), ("Light", false)] {
        for label in ["Light", "Dark", "System", "Green", "Blue", "Purple", "Orange", "Automatic"] {
            assert!(has_text(&shapes, label), "the full label {label} must fit");
        }
        h.click(text_center(&shapes, name));
        h.frame(vec![egui::Event::PointerGone]);
        shapes = h.frames(3);
        assert_eq!(h.app.ui.dark, dark);
        assert_eq!(h.app.session.prefs.theme, name.to_lowercase());
        let (label_index, label_pos, ink) = shapes
            .iter()
            .enumerate()
            .find_map(|(idx, shape)| match shape {
                egui::Shape::Text(t) if t.galley.text() == name => {
                    let colour = t.galley.job.sections[0].format.color;
                    let ink = t.override_text_color.unwrap_or(if colour == egui::Color32::PLACEHOLDER { t.fallback_color } else { colour });
                    let pos = t.pos + t.galley.size() * 0.5;
                    Some((idx, pos, ink))
                }
                _ => None,
            })
            .expect("selected theme label");
        assert_eq!(ink, Tokens::get(&h.ctx).text, "{name} should keep the theme’s label colour while selected");
        let style = h.ctx.global_style();
        let mut fill = style.visuals.panel_fill;
        let mut painted_button = false;
        for shape in &shapes[..label_index] {
            if let egui::Shape::Rect(r) = shape
                && r.rect.contains(label_pos)
                && r.rect.height() <= 40.0
                && r.fill != egui::Color32::TRANSPARENT
            {
                fill = crate::theme::over(r.fill, fill);
                painted_button = true;
            }
        }
        assert!(painted_button, "{name} must paint a selected button fill behind its label");
        assert_ne!(fill, style.visuals.panel_fill, "{name} selected fill must differ from the panel background");
        assert!(crate::theme::ratio(ink, fill) >= 4.5, "{name} must be readable on its selected fill, {ink:?} on {fill:?}");
    }
    h.click(text_center(&shapes, "Blue"));
    h.frames(3);
    assert_eq!(h.app.session.prefs.accent, "#0D99FF");
    assert_eq!(Tokens::get(&h.ctx).accent, crate::theme::accent_color("#0D99FF"));
}

#[test]
fn shared_fields_use_the_new_theme_on_the_first_frame_after_switching() {
    use crate::live_tests::Harness;
    use egui::accesskit::Role;

    let (mut h, _) = Harness::new();
    h.ctx.enable_accesskit();
    h.app.session.prefs.theme = "light".into();
    h.preferences_showing("Spacing");
    h.skip(0.5);
    h.frames(3);
    assert!(!h.app.ui.dark);

    // Switch to dark theme and render ONLY ONE frame: shared Craft number fields must already
    // draw with dark theme surface colours on that very first frame (no 1-frame lag).
    h.app.session.execute("view.themeDark", &json!({})).unwrap();
    let out = h.frame_output(vec![]);
    let shapes = crate::live_tests::flat(&out.shapes);
    let tree = out.platform_output.accesskit_update.expect("AccessKit tree");
    let (_, spacing) = tree.nodes.iter().find(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Spacing")).expect("Spacing field");
    let pos = crate::plugins_browse_tests::centre(spacing);
    let dark_field = Tokens::dark().field;
    let light_field = Tokens::light().field;
    let field_fills: Vec<egui::Color32> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if r.rect.contains(pos) && r.rect.height() <= 32.0 && r.fill != egui::Color32::TRANSPARENT => Some(r.fill),
            _ => None,
        })
        .collect();
    assert!(
        field_fills.contains(&dark_field),
        "first frame after switching to dark should paint Spacing field with dark fill {dark_field:?}, got {field_fills:?} (light was {light_field:?})"
    );
    assert!(
        !field_fills.contains(&light_field),
        "first frame after switching to dark must not paint stale light fill {light_field:?}, got {field_fills:?}"
    );
}
