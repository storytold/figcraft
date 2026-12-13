//! The preview pane in an OS window of its own (#1592): its pop-out button sits next to Close
//! where the app can open another window, the same prototype keeps playing in it, and a
//! one-window build keeps the pane over the canvas. The window moves, snaps, minimizes and
//! maximizes like any other (#3153): where the app draws its own title bar, so does the preview's.

use egui::{Event, PointerButton, Pos2, RawInput, Rect, ViewportCommand, ViewportId, pos2, vec2};
use serde_json::json;

use crate::TitleBar;
use crate::present_tab_tests::{click, presenting};
use crate::present_tests::{Ui, setup};

fn windowed(u: &Ui) -> bool {
    u.app.inspect()["previewWindow"] == json!(true)
}

/// Click the second button from the right of the pane's bar (24 wide, 6 from the edge, 2 apart),
/// the pointer over it first.
fn click_second_button(u: &mut Ui) {
    let r = u.pane();
    let at = pos2(r.max.x - 6.0 - 24.0 - 2.0 - 12.0, r.min.y + 18.0);
    u.frame(vec![Event::PointerMoved(at)]);
    click(u, at);
}

/// The pane pops out with a screen reader running too, and its window publishes its own
/// screen-reader tree, as every window does.
#[test]
fn the_pane_pops_out_with_a_screen_reader_running() {
    let (mut u, ..) = setup();
    let second = crate::present_window_tests::Second::install(&u);
    u.ctx.enable_accesskit();
    u.run("proto.preview", json!({}));
    click_second_button(&mut u);
    assert!(windowed(&u), "the pop-out button sits next to Close");
    second.frame(&mut u, vec![]);
    let tree = second.tree();
    for name in ["Restart", "Close preview", "Return preview to the editor"] {
        assert!(
            tree.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(name)),
            "{name} is named in the window"
        );
    }
}

#[test]
fn the_pane_pops_out_and_back_where_the_app_has_windows() {
    let (mut u, a, _, _) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.preview", json!({}));
    assert!(!windowed(&u));
    click_second_button(&mut u);
    assert!(windowed(&u), "the pop-out button sits next to Close");
    assert!(!presenting(&u));
    assert_eq!(u.preview()["current"], json!(a), "the same prototype keeps playing");
    u.frames(2, Vec::new);
    assert!(windowed(&u) && u.app.ui.preview.is_some());
    // Back over the canvas through the control channel, then straight into a window by command.
    crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"previewWindow": false})).unwrap();
    assert!(!windowed(&u));
    u.run("proto.preview", json!({"window": true}));
    assert!(windowed(&u));
    u.run("proto.closePreview", json!({}));
    assert!(crate::control::handle(&mut u.app, &u.ctx, "ui.set", &json!({"previewWindow": true})).is_err(), "no preview is open");
}

#[test]
fn a_one_window_build_has_no_pop_out_button() {
    let (mut u, _, _, _) = setup();
    u.run("proto.preview", json!({}));
    click_second_button(&mut u);
    assert!(presenting(&u), "the second button is Present: no pop-out button before it");
    assert!(!windowed(&u));
}

#[test]
fn the_window_moves_snaps_and_has_its_buttons() {
    let size = vec2(360.0, 640.0);
    for own_title_bar in [false, true] {
        let b = crate::present::pane_window(size, own_title_bar);
        assert_eq!(b.decorations, Some(!own_title_bar), "the system draws the frame unless the window draws its own title bar");
        assert_eq!((b.resizable, b.minimize_button, b.maximize_button), (Some(true), Some(true), Some(true)), "{own_title_bar}");
        assert_eq!(b.position, None, "the app never places the window, so the person can move it");
        // The same builder each frame: nothing moves or resizes the window back.
        assert_eq!(crate::present::pane_window(size, own_title_bar), b);
    }
}

#[test]
fn the_window_draws_its_own_title_bar_where_the_app_does() {
    for (title_bar, own) in [(TitleBar::Native, false), (TitleBar::Inset, false), (TitleBar::Custom, true)] {
        assert_eq!(crate::present::own_title_bar(title_bar), own, "{title_bar:?}");
    }
}

#[test]
fn its_own_title_bar_keeps_the_prototype_its_room() {
    let size = vec2(360.0, 640.0);
    assert_eq!(crate::present::pane_window(size, false).inner_size, Some(size));
    let own = crate::present::pane_window(size, true);
    let (inner, min) = (own.inner_size.unwrap(), own.min_inner_size.unwrap());
    assert!(inner.y > size.y && inner.x == size.x, "the title bar is added above the prototype");
    assert!(min.y > 260.0);
}

/// The preview window's own title bar, drawn alone in a headless window.
struct Bar {
    ctx: egui::Context,
    time: f64,
    maximized: bool,
    captions: craft_window::policy::Captions,
}

const BAR: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(400.0, 32.0) };

impl Bar {
    fn new() -> Self {
        let captions =
            craft_window::policy::Captions { family: craft_window::policy::CaptionFamily::Windows, layout: craft_window::Layout::default() };
        Self::with(captions)
    }

    /// The bar the preview draws on a desktop with `captions`.
    fn with(captions: craft_window::policy::Captions) -> Self {
        Self { ctx: crate::framework::headless_context(), time: 0.0, maximized: false, captions: crate::present::pane_captions(&captions) }
    }

    /// One frame: the window commands it sent and whether Close was clicked.
    fn frame(&mut self, events: Vec<Event>) -> (Vec<ViewportCommand>, bool) {
        self.time += 1.0 / 60.0;
        let mut input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))), time: Some(self.time), events, ..Default::default() };
        input.viewports.entry(ViewportId::ROOT).or_default().maximized = Some(self.maximized);
        let captions = &self.captions;
        let mut closed = false;
        let mut out = self.ctx.run_ui(input, |ui| closed = crate::present::pane_title_bar(ui, captions, BAR, "Prototype preview"));
        out.textures_delta.clear();
        (out.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default(), closed)
    }

    fn button(&mut self, p: Pos2, pressed: bool) -> (Vec<ViewportCommand>, bool) {
        self.frame(vec![
            Event::PointerMoved(p),
            Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Default::default() },
        ])
    }

    fn click(&mut self, p: Pos2) -> (Vec<ViewportCommand>, bool) {
        let (mut cmds, a) = self.button(p, true);
        let (more, b) = self.button(p, false);
        cmds.extend(more);
        (cmds, a || b)
    }
}

/// The middle of window button `k` (0 minimize, 1 maximize, 2 close) at the bar's right end.
fn window_button(k: usize) -> Pos2 {
    pos2(BAR.max.x - 46.0 * (3 - k) as f32 + 23.0, BAR.center().y)
}

#[test]
fn its_own_title_bar_drags_maximizes_minimizes_and_closes() {
    let mut b = Bar::new();
    b.frame(vec![]);
    let empty = pos2(200.0, 16.0);
    // Dragging the bar hands the move to the system, which also snaps the window to the screen.
    let (mut cmds, _) = b.button(empty, true);
    for k in 1..=5 {
        cmds.extend(b.frame(vec![Event::PointerMoved(empty + vec2(8.0 * k as f32, 2.0))]).0);
    }
    cmds.extend(b.button(empty + vec2(40.0, 10.0), false).0);
    assert!(cmds.contains(&ViewportCommand::StartDrag), "{cmds:?}");
    b.time += 1.0;
    let (mut cmds, _) = b.click(empty);
    cmds.extend(b.click(empty).0);
    assert!(cmds.contains(&ViewportCommand::Maximized(true)), "double-click maximizes: {cmds:?}");
    b.time += 1.0;
    assert!(b.click(window_button(0)).0.contains(&ViewportCommand::Minimized(true)));
    assert!(b.click(window_button(1)).0.contains(&ViewportCommand::Maximized(true)));
    b.maximized = true;
    b.frame(vec![]);
    assert!(b.click(window_button(1)).0.contains(&ViewportCommand::Maximized(false)), "a maximized window restores");
    let (cmds, closed) = b.click(window_button(2));
    assert!(closed && !cmds.contains(&ViewportCommand::Close), "Close is the preview's own: it returns to the editor");
}

/// A GNOME `button-layout` with Close only (`appmenu:close`, or `close:` at the left) still gives
/// the frameless preview window Minimize and Maximize, next to Close; a layout that has them is
/// kept as the desktop has it.
#[test]
fn a_close_only_desktop_layout_still_gets_minimize_and_maximize() {
    use craft_ui::shell::{Caption, CaptionFamily, CaptionPlan, Captions};
    for (layout, left) in [("appmenu:close", false), ("close:", true), (":", false)] {
        let desktop = Captions { family: CaptionFamily::Adwaita, layout: craft_window::Layout::parse(layout) };
        let mut b = Bar::with(desktop);
        let slots = CaptionPlan::new(&b.captions, false).place(BAR, BAR.min.x, BAR.max.x);
        let at = |caption| slots.iter().find(|s| s.caption == caption).map(|s| s.rect.center()).expect("the button is there");
        for c in [Caption::Minimize, Caption::Maximize, Caption::Close] {
            assert_eq!(at(c).x < BAR.center().x, left, "{layout}: {c:?} at the end Close was at");
        }
        b.frame(vec![]);
        assert!(b.click(at(Caption::Minimize)).0.contains(&ViewportCommand::Minimized(true)), "{layout}");
        b.time += 1.0;
        assert!(b.click(at(Caption::Maximize)).0.contains(&ViewportCommand::Maximized(true)), "{layout}");
        b.time += 1.0;
        assert!(b.click(at(Caption::Close)).1, "{layout}");
    }
    let full = Captions { family: CaptionFamily::Adwaita, layout: craft_window::Layout::parse("close,minimize,maximize:appmenu") };
    let kept = crate::present::pane_captions(&full);
    assert_eq!(kept.layout, full.layout, "a layout with all three buttons is the desktop's");
}
