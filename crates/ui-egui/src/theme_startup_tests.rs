//! Startup and system-theme changes through the real UI frame, before any settling frames.

use egui::{Context, RawInput, Theme};
use figcraft_engine::{Prefs, Session};
use serde_json::json;

use crate::{FigApp, NoServices, Services, theme::Tokens};

fn frame(ctx: &Context, app: &mut FigApp, system: Option<Theme>) {
    app.before_input(ctx);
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
    for os in [Theme::Dark, Theme::Light, Theme::Dark] {
        frame(&ctx, &mut app, Some(os));
        assert_eq!(Tokens::get(&ctx).dark, os == Theme::Dark);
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

/// Services that keep the preferences last saved.
struct Saves(std::sync::Arc<std::sync::Mutex<Option<Prefs>>>);
impl Services for Saves {
    fn save_prefs(&mut self, prefs: &Prefs) {
        *self.0.lock().unwrap() = Some(prefs.clone());
    }
}

/// Turn Enhanced contrast on or off from the window (Preferences, the menus).
fn by_window(app: &mut FigApp, _: &Context, on: bool) {
    app.run("pref.enhancedContrast", json!({"on": on}));
}

/// Turn Enhanced contrast on or off from automation attached to the window (`engine.execute`).
fn by_automation(app: &mut FigApp, ctx: &Context, on: bool) {
    crate::control::handle(app, ctx, "engine.execute", &json!({"command": "pref.enhancedContrast", "params": {"on": on}})).unwrap();
}

/// Turn Enhanced contrast on or off inside a batch from automation (`command.batch`, MCP's batch tool).
fn by_batch(app: &mut FigApp, ctx: &Context, on: bool) {
    let batch = json!({"commands": [{"command": "pref.enhancedContrast", "params": {"on": on}}]});
    crate::control::handle(app, ctx, "engine.execute", &json!({"command": "command.batch", "params": batch})).unwrap();
}

#[test]
fn enhanced_contrast_restyles_both_themes_is_kept_and_announced() {
    let ways: [fn(&mut FigApp, &Context, bool); 3] = [by_window, by_automation, by_batch];
    for (manual, set) in ["view.themeLight", "view.themeDark"].into_iter().flat_map(|m| ways.map(|w| (m, w))) {
        let saved = std::sync::Arc::default();
        let ctx = crate::framework::headless_context();
        ctx.enable_accesskit();
        // A file open: a batch runs in one.
        let mut app = FigApp::new(Session::new(), Box::new(Saves(std::sync::Arc::clone(&saved))));
        app.session.execute(manual, &json!({})).unwrap();
        frame(&ctx, &mut app, Some(Theme::Light));
        let before = Tokens::get(&ctx);
        assert!(!before.contrast);
        set(&mut app, &ctx, true);
        let said_on = announced(&ctx, &mut app, "Enhanced contrast on");
        // Every panel reads the tokens and egui's visuals: both changed, the theme kept.
        let after = Tokens::get(&ctx);
        assert!(after.contrast && after.dark == before.dark, "{manual}: the same theme, enhanced");
        assert_ne!(after.border, before.border, "{manual}: stronger dividers");
        assert_eq!(ctx.global_style().visuals.widgets.noninteractive.bg_stroke.color, after.border, "{manual}: egui's visuals follow");
        assert!(saved.lock().unwrap().as_ref().is_some_and(|p: &Prefs| p.enhanced_contrast), "{manual}: kept at once");
        assert!(said_on, "{manual}: turning it on is announced");
        set(&mut app, &ctx, false);
        assert!(announced(&ctx, &mut app, "Enhanced contrast off"), "{manual}: turning it off is announced");
        assert_eq!(Tokens::get(&ctx), before, "{manual}: back to the plain theme");
        assert!(saved.lock().unwrap().as_ref().is_some_and(|p: &Prefs| !p.enhanced_contrast), "{manual}: off is kept too");
    }
}

/// With enhanced contrast, the right panel's Share button, filled with the accent, has an edge that
/// stands 3:1 apart from the panel, at rest and under the pointer.
#[test]
fn enhanced_contrast_edges_the_share_button() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    u.app.session.execute("view.themeLight", &json!({})).unwrap();
    u.app.session.prefs.enhanced_contrast = true;
    let share = |u: &mut crate::layers_drag_tests::Ui, events: Vec<egui::Event>| {
        let shapes = crate::live_tests::flat(&u.frame_output(events).shapes);
        let t = Tokens::get(&u.ctx);
        let rects: Vec<_> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Rect(r) => Some(r.clone()),
                _ => None,
            })
            .collect();
        // The accent-filled button in the right panel's top bar.
        let button = rects
            .iter()
            .find(|r| (r.fill == t.accent || r.fill == t.accent_hover) && r.rect.min.x > u.screen.x - 240.0 && r.rect.width() >= 40.0)
            .expect("the Share button")
            .rect;
        let edge = rects.iter().find(|r| r.rect == button && r.stroke.width > 0.0).map(|r| r.stroke.color);
        (button, edge, t)
    };
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let (button, edge, t) = share(&mut u, vec![]);
    assert!(t.contrast);
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    let edge = edge.expect("the Share button is edged");
    assert!(c(edge).contrast(c(t.panel)) >= 3.0, "its edge {edge:?} stands out from the panel");
    u.frame(vec![egui::Event::PointerMoved(button.center())]);
    let (_, hovered, _) = share(&mut u, vec![egui::Event::PointerMoved(button.center())]);
    assert!(hovered.is_some_and(|e| c(e).contrast(c(t.panel)) >= 3.0), "edged under the pointer too");
}

/// With enhanced contrast in either theme, every control filled with the accent in the window (the
/// toolbar's chosen tool, the Share button, the Actions button while its panel is open) has an
/// edge that stands 3:1 apart from the panel and toolbar surfaces.
#[test]
fn enhanced_contrast_edges_every_accent_filled_control() {
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    for theme in ["view.themeLight", "view.themeDark"] {
        let mut u = crate::layers_drag_tests::Ui::new(Session::new());
        u.app.session.execute(theme, &json!({})).unwrap();
        u.app.session.prefs.enhanced_contrast = true;
        for actions_open in [false, true] {
            if actions_open {
                crate::menus::invoke(&mut u.app, "app.actions");
                assert!(u.app.ui.palette.is_some(), "{theme}: the Actions panel is open");
            }
            for _ in 0..3 {
                u.frame(vec![]);
            }
            let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
            let t = Tokens::get(&u.ctx);
            assert!(t.contrast);
            let rects: Vec<_> = shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Rect(r) => Some(r.clone()),
                    _ => None,
                })
                .collect();
            let filled: Vec<_> = rects.iter().filter(|r| r.fill == t.accent && r.rect.width() >= 20.0 && r.rect.height() >= 20.0).collect();
            // The chosen Move tool and Share at least, and Actions while open.
            assert!(filled.len() >= if actions_open { 3 } else { 2 }, "{theme}: accent-filled controls drawn: {}", filled.len());
            if actions_open {
                let actions = u.app.ui.actions_rect.expect("the Actions button");
                assert!(filled.iter().any(|r| r.rect == actions), "{theme}: the open Actions button is filled");
            }
            for f in filled {
                let edge = rects
                    .iter()
                    .find(|r| r.rect == f.rect && r.stroke.width > 0.0)
                    .map(|r| r.stroke.color)
                    .unwrap_or_else(|| panic!("{theme}: the accent-filled control at {:?} is edged", f.rect));
                for bg in [t.panel, t.bg] {
                    let ratio = c(edge).contrast(c(bg));
                    assert!(ratio >= 3.0, "{theme}: the edge {edge:?} at {:?} on {bg:?} is {ratio:.2}:1", f.rect);
                }
            }
        }
    }
}

/// Whether one of the next few frames (the toast's area sizes itself, unseen, on its first) gives
/// screen readers `text` in a polite live region.
fn announced(ctx: &Context, app: &mut FigApp, text: &str) -> bool {
    (0..3).any(|_| {
        app.before_input(ctx);
        let mut out = ctx.run_ui(RawInput { system_theme: Some(Theme::Light), ..Default::default() }, |ui| app.ui(ui));
        out.textures_delta.clear();
        out.platform_output.accesskit_update.is_some_and(|u| {
            u.nodes
                .iter()
                .any(|(_, n)| n.role() == egui::accesskit::Role::Status && n.label() == Some(text) && n.live() == Some(egui::accesskit::Live::Polite))
        })
    })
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
