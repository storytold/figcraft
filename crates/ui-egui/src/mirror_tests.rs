//! A right-to-left UI language mirrors the window, driven through egui headless: the icon rail
//! and the layers panel go on the right, the Design panel on the left, their edges still size them
//! (now dragged the other way) and the widths are the same preferences; egui's own chrome (scroll
//! bars, submenus) mirrors with it, and an English window is as it was.

use egui::pos2;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::{PANEL_DEFAULT, layers};

pub(crate) const WINDOW_W: f32 = 1440.0;

fn ui(mirrored: bool) -> Ui {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap();
    ui_from(s, mirrored)
}

fn ui_from(s: Session, mirrored: bool) -> Ui {
    let mut u = Ui::new(s);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u.frame(vec![]);
    u
}

/// The canvas's left and right x.
fn canvas(u: &Ui) -> (f32, f32) {
    (u.app.canvas.rect.min.x, u.app.canvas.rect.max.x)
}

/// Press on `from`, move to `to` in steps and let go.
fn drag(u: &mut Ui, from: egui::Pos2, to: egui::Pos2) {
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
}

#[test]
fn the_design_panel_is_on_the_left_and_the_layers_on_the_right() {
    let u = ui(true);
    let (left, right) = canvas(&u);
    assert_eq!(left, PANEL_DEFAULT, "the Design panel from the window's left edge");
    assert_eq!(right, WINDOW_W - layers::RAIL_WIDTH - PANEL_DEFAULT, "the layers panel and the rail on the right");
    // egui keeps a point between a side panel and the canvas, on the canvas side.
    let design = u.app.ui.right_panel_rect.expect("the Design panel drew");
    assert_eq!((design.min.x, design.max.x), (0.0, PANEL_DEFAULT - 1.0));
    assert!(u.ctx.global_style().right_to_left, "egui's chrome mirrors too");
}

#[test]
fn an_english_window_is_as_it_was() {
    let u = ui(false);
    let (left, right) = canvas(&u);
    assert_eq!((left, right), (layers::RAIL_WIDTH + PANEL_DEFAULT, WINDOW_W - PANEL_DEFAULT));
    let design = u.app.ui.right_panel_rect.expect("the Design panel drew");
    assert_eq!((design.min.x, design.max.x), (WINDOW_W - PANEL_DEFAULT + 1.0, WINDOW_W));
    assert!(!u.ctx.global_style().right_to_left);
}

#[test]
fn mirrored_edges_size_their_panels_dragged_the_other_way() {
    let mut u = ui(true);
    let (left, right) = canvas(&u);
    // The layers panel's edge (the canvas's right), 60 to the left: the layers panel 60 wider.
    drag(&mut u, pos2(right, 400.0), pos2(right - 60.0, 400.0));
    assert_eq!((u.app.ui.left_width, u.app.ui.right_width), (PANEL_DEFAULT + 60.0, PANEL_DEFAULT));
    assert_eq!(canvas(&u), (left, right - 60.0));
    // The Design panel's edge (the canvas's left), 40 to the right: the Design panel 40 wider.
    drag(&mut u, pos2(left, 400.0), pos2(left + 40.0, 400.0));
    assert_eq!((u.app.ui.left_width, u.app.ui.right_width), (PANEL_DEFAULT + 60.0, PANEL_DEFAULT + 40.0));
    assert_eq!(canvas(&u), (left + 40.0, right - 60.0));
    // The same preferences as an English window's.
    assert_eq!(u.app.session.prefs.panel_widths, (PANEL_DEFAULT + 60.0, PANEL_DEFAULT + 40.0));
}

#[test]
fn closing_the_layers_panel_gives_the_canvas_the_right_side() {
    let mut u = ui(true);
    u.app.ui.close_left_panel();
    u.frame(vec![]);
    assert_eq!(canvas(&u), (PANEL_DEFAULT, WINDOW_W - layers::RAIL_WIDTH), "only the rail is left on the right");
}

#[test]
fn switching_back_unmirrors_the_window_and_egui() {
    let mut u = ui(true);
    u.app.ui.mirrored = false;
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(canvas(&u), (layers::RAIL_WIDTH + PANEL_DEFAULT, WINDOW_W - PANEL_DEFAULT));
    assert!(!u.ctx.global_style().right_to_left);
}

/// One frame of `add` in a 240-wide panel, with egui's `right_to_left` as given.
fn panel(rtl: bool, add: impl Fn(&mut egui::Ui)) {
    let ctx = egui::Context::default();
    ctx.all_styles_mut(|s| s.right_to_left = rtl);
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(240.0, 400.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| add(ui));
    out.textures_delta.clear();
}

#[test]
fn flipping_mirrors_across_the_rect_and_only_when_asked() {
    use crate::widgets::{flip_rect, flip_x};
    let within = egui::Rect::from_min_max(pos2(100.0, 0.0), pos2(340.0, 40.0));
    assert_eq!(flip_x(true, within, 116.0), 324.0, "16 in from the left becomes 16 in from the right");
    assert_eq!(flip_x(false, within, 116.0), 116.0);
    let r = egui::Rect::from_min_max(pos2(108.0, 8.0), pos2(132.0, 32.0));
    assert_eq!(flip_rect(true, within, r), egui::Rect::from_min_max(pos2(308.0, 8.0), pos2(332.0, 32.0)));
    assert_eq!(flip_rect(false, within, r), r);
}

#[test]
fn a_panel_row_starts_at_its_right_end_when_mirrored() {
    use crate::widgets::{GUTTER, PAD};
    for rtl in [false, true] {
        panel(rtl, |ui| {
            let mut placed = Vec::new();
            crate::right::row_rect(ui, 32.0, |ui| {
                placed.push(ui.allocate_exact_size(egui::vec2(50.0, 24.0), egui::Sense::hover()).0);
                placed.push(ui.allocate_exact_size(egui::vec2(50.0, 24.0), egui::Sense::hover()).0);
            });
            let w = ui.max_rect().width();
            let (first, second) = (placed[0], placed[1]);
            if rtl {
                assert_eq!(first.max.x, w - PAD, "the first control 16 in from the right");
                assert_eq!(second.max.x, first.min.x - GUTTER, "the next one to its left");
            } else {
                assert_eq!(first.min.x, PAD, "the first control 16 in from the left");
                assert_eq!(second.min.x, first.max.x + GUTTER, "the next one to its right");
            }
        });
    }
}

#[test]
fn a_rows_end_buttons_are_on_its_left_when_mirrored() {
    for rtl in [false, true] {
        panel(rtl, |ui| {
            let mut buttons = Vec::new();
            crate::right::row_rect(ui, 32.0, |ui| {
                crate::widgets::tight_end(ui, |ui| {
                    buttons.push(ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover()).0);
                    buttons.push(ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover()).0);
                });
            });
            let w = ui.max_rect().width();
            let last = buttons[1];
            if rtl {
                assert_eq!(last.min.x, crate::widgets::PAD_RIGHT, "the last button 8 in from the left");
                assert!(buttons[0].min.x > last.min.x);
            } else {
                assert_eq!(last.max.x, w - crate::widgets::PAD_RIGHT, "the last button 8 in from the right");
            }
        });
    }
}

#[test]
fn a_name_is_painted_from_its_start_edge() {
    for rtl in [false, true] {
        panel(rtl, |ui| {
            crate::theme::install_fonts(ui.ctx(), false, 0);
            let font = crate::theme::regular(11.0);
            let start = pos2(200.0, 20.0);
            let r = crate::bidi::paint_name_from(ui.painter(), start, rtl, "Home — Dark", font, egui::Color32::WHITE, 150.0);
            assert!(r.width() > 0.0);
            if rtl {
                assert_eq!(r.max.x, 200.0, "its right end on the start");
            } else {
                assert_eq!(r.min.x, 200.0, "its left end on the start");
            }
        });
    }
}

#[test]
fn a_minimized_window_has_its_expand_button_where_the_rail_was() {
    use egui::accesskit::Role;
    for mirrored in [true, false] {
        let mut u = ui(mirrored);
        u.app.run("select.set", json!({"ids": []}));
        u.app.run("view.minimize", json!({"on": true}));
        u.frame(vec![]);
        let expand = crate::panel_width_tests::control(&mut u, Role::Button, "Expand the interface").expect("the Expand button");
        // 32 wide, 8 from the window's edge.
        let x = if mirrored { WINDOW_W - 24.0 } else { 24.0 };
        assert_eq!(expand.x, x, "mirrored: {mirrored}");
    }
}

/// With the rulers on, the minimized window's Expand button sits in the canvas past them, not on
/// them: below the top ruler, and right of the left one when it's on that side.
#[test]
fn a_minimized_window_keeps_its_expand_button_off_the_rulers() {
    use egui::accesskit::Role;
    for mirrored in [true, false] {
        let mut u = ui(mirrored);
        u.app.run("select.set", json!({"ids": []}));
        u.app.run("view.minimize", json!({"on": true}));
        u.app.run("view.rulers", json!({"on": true}));
        u.frame(vec![]);
        let canvas = u.app.canvas.rect;
        let expand = crate::panel_width_tests::control(&mut u, Role::Button, "Expand the interface").expect("the Expand button");
        // The button is 32 points square, `expand` its centre.
        assert!(expand.y - 16.0 > canvas.min.y + crate::canvas::RULER, "below the top ruler (mirrored: {mirrored})");
        if !mirrored {
            assert!(expand.x - 16.0 > canvas.min.x + crate::canvas::RULER, "right of the left ruler");
        }
    }
}

/// A narrow window's panel buttons keep their size and sit in the canvas past the rulers, whichever
/// panel is open (the strip beside it grows to hold them) and in either direction.
#[test]
fn a_narrow_windows_panel_buttons_keep_off_the_rulers() {
    use crate::MobilePanel;
    use egui::accesskit::Role;
    for mirrored in [true, false] {
        for panel in [None, Some(MobilePanel::Left), Some(MobilePanel::Right)] {
            let mut u = ui(mirrored);
            u.screen = egui::vec2(390.0, 844.0);
            u.app.run("view.rulers", json!({"on": true}));
            u.app.ui.mobile_panel = panel;
            u.ctx.enable_accesskit();
            u.frame(vec![]);
            let out = u.frame_output(vec![]);
            let canvas = u.app.canvas.rect;
            let ruler = f64::from(crate::canvas::RULER);
            let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
            for name in ["Layers", "Design"] {
                // The panel button of that name: the one 40 points square (other controls share it).
                let b = nodes
                    .iter()
                    .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(name))
                    .find_map(|(_, n)| n.bounds().filter(|b| (b.width() - 40.0).abs() < 0.5 && (b.height() - 40.0).abs() < 0.5))
                    .expect("the panel button");
                let at = format!("{name}, {panel:?}, mirrored: {mirrored}");
                assert!(b.y0 > f64::from(canvas.min.y) + ruler, "below the top ruler ({at})");
                assert!(
                    b.x0 > f64::from(canvas.min.x) + ruler && b.x1 <= f64::from(canvas.max.x),
                    "on the canvas past the left ruler ({at}): {b:?} {canvas:?}"
                );
            }
        }
    }
}

/// Mirrored, a layer's icon sits at its row's right end (8 + 4 + 22 points in from it), and a
/// double-click there zooms to the layer instead of renaming it, as on the left in English.
#[test]
fn a_double_click_on_a_mirrored_layers_icon_zooms_to_it() {
    use egui::{Event, Pos2};
    let mut s = Session::new();
    let far = crate::layers_wide_names_tests::named(&mut s, "far", None);
    s.execute("node.set", &json!({"ids": [far], "props": {"x": 3000}})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = ui_from(s, true);
    let over = |u: &mut Ui, p: Pos2| {
        u.app.session.ds_mut().unwrap().hover = None;
        u.frame(vec![Event::PointerMoved(p)]);
        u.app.session.ds().unwrap().hover == Some(far)
    };
    let panel_end = WINDOW_W - layers::RAIL_WIDTH;
    let ys: Vec<f32> = (60..900).step_by(2).map(|y| y as f32).filter(|&y| over(&mut u, pos2(panel_end - 40.0, y))).collect();
    let y = (ys.first().expect("the row") + ys.last().expect("the row")) / 2.0;
    let right = (0..120).map(|d| panel_end - d as f32).find(|&x| over(&mut u, pos2(x, y))).expect("the row's right edge");
    let icon = pos2(right - 34.0, y);
    let view = |u: &Ui| {
        let v = &u.app.session.ds().unwrap().view;
        (v.cx, v.cy, v.zoom)
    };
    let before = view(&u);
    for _ in 0..2 {
        u.button(icon, true);
        u.button(icon, false);
    }
    u.frame(vec![]);
    assert_eq!(u.app.ui.rename, None, "a double-click on the icon renames nothing");
    assert_eq!(u.app.session.selection(), vec![far], "the layer is selected");
    assert_ne!(view(&u), before, "the view moved to the layer");
}

/// A list as wide as a long name (#1904) mirrors across its whole width, so mirrored it starts
/// scrolled to its right end, where the rows start: the names start at the panel's start edge,
/// not past it. English, Arabic, then English again, as when the UI language is switched: each
/// direction keeps its own scroll position.
#[test]
fn a_wide_layers_list_starts_where_its_rows_start() {
    use crate::layers_wide_names_tests::{named, painted};
    let mut s = Session::new();
    named(&mut s, "Size=small, Type=primary, State=default, Icon=leading, Width=full", None);
    named(&mut s, "Short", None);
    let mut u = Ui::new(s);
    for mirrored in [false, true, false] {
        u.app.ui.mirrored = mirrored;
        u.frame(vec![]);
        u.frame(vec![]);
        let panel = if mirrored {
            (WINDOW_W - layers::RAIL_WIDTH - PANEL_DEFAULT)..=(WINDOW_W - layers::RAIL_WIDTH)
        } else {
            layers::RAIL_WIDTH..=(layers::RAIL_WIDTH + PANEL_DEFAULT)
        };
        for name in ["Short", "Size=small"] {
            let (_, p, size) = painted(&mut u, name);
            let start = if mirrored { p.x + size.x } else { p.x };
            assert!(panel.contains(&start), "mirrored: {mirrored}, {name} starts at {start}, outside the panel {panel:?}");
        }
    }
}

/// The x of every filled shape painted in the component colour inside `panel`'s header strip.
fn component_icon_xs(u: &mut Ui, panel: egui::Rect) -> Vec<f32> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Path(p) if p.fill == crate::theme::COMPONENT => out.push(p.visual_bounding_rect().center()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let frame = u.frame_output(vec![]);
    let mut at = Vec::new();
    frame.shapes.iter().for_each(|c| walk(&c.shape, &mut at));
    at.into_iter().filter(|p| panel.x_range().contains(p.x) && p.y < 190.0).map(|p| p.x).collect()
}

#[test]
fn a_mirrored_header_paints_the_component_icon_right_of_its_name() {
    for mirrored in [false, true] {
        let mut s = Session::new();
        let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Knapp"})).unwrap();
        let c = s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
        s.execute("select.set", &json!({"ids": [c["id"]]})).unwrap();
        let mut u = ui_from(s, mirrored);
        let panel = u.app.ui.right_panel_rect.expect("the Design panel drew");
        let name = crate::export_preview_tests::labelled(&mut u)
            .into_iter()
            .find(|(t, at)| t == "Knapp" && panel.x_range().contains(at.x) && at.y < 190.0)
            .map(|(_, at)| at.x)
            .expect("the header names the component");
        let icon = component_icon_xs(&mut u, panel);
        assert!(!icon.is_empty(), "mirrored: {mirrored}, no component icon in the header");
        for x in icon {
            assert_eq!(x > name, mirrored, "mirrored: {mirrored}, icon at {x}, name at {name}");
        }
    }
}

/// Where each `text` painted is (a galley laid out from its right end lies left of its position).
pub(crate) fn text_rects(shapes: &[egui::Shape], text: &str) -> Vec<egui::Rect> {
    shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.rect.translate(t.pos.to_vec2())),
            _ => None,
        })
        .collect()
}

/// Each of `texts`, the first painted inside `within` (a window x range in English; mirrored, the
/// same range mirrored), sits mirrored across the window: its right end as far in from the
/// window's right edge as its English left end is from the left one, on the same line.
fn assert_texts_mirrored(english: &[egui::Shape], mirrored: &[egui::Shape], within: std::ops::RangeInclusive<f32>, texts: &[&str]) {
    let flipped = (WINDOW_W - within.end())..=(WINDOW_W - within.start());
    for text in texts {
        let find = |shapes: &[egui::Shape], x: &std::ops::RangeInclusive<f32>| {
            text_rects(shapes, text).into_iter().find(|r| x.contains(&r.center().x)).unwrap_or_else(|| panic!("no {text:?} in {x:?}"))
        };
        let (en, rtl) = (find(english, &within), find(mirrored, &flipped));
        let (want, got) = (en.min.x, WINDOW_W - rtl.max.x);
        assert!((want - got).abs() <= 1.0, "{text:?}: {got} in from the right mirrored, {want} in from the left in English");
        assert_eq!(en.min.y, rtl.min.y, "{text:?}: on the same line");
    }
}

/// The Design panel's width in the Inspect tests.
const INSPECT_W: f32 = 400.0;

/// The Inspect tab of a selected 300 × 200 rectangle with a measurement and a dev resource.
fn inspect(mirrored: bool) -> Vec<egui::Shape> {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("devResource.add", &json!({"id": r, "url": "https://example.com/spec", "name": "Spec"})).unwrap();
    let mut u = ui_from(s, mirrored);
    u.app.run("devMode.addMeasurement", json!({"from": r, "side": "top"}));
    // Wide enough that no text the tests look for ends with an ellipsis in any UI font.
    u.app.run("view.panelWidths", json!({"left": PANEL_DEFAULT, "right": INSPECT_W}));
    u.app.ui.right_tab = crate::RightTab::Inspect;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.right_width, INSPECT_W, "the Design panel is as wide as asked");
    crate::live_tests::flat(&u.frame_output(vec![]).shapes)
}

/// Mirrored, the Inspect tab's rows run from the right: a property's label at the right and its
/// value to its left, the code language, a measurement and a dev resource from the right.
#[test]
fn the_inspect_panels_rows_mirror() {
    let (english, mirrored) = (inspect(false), inspect(true));
    let measured = crate::live_tests::texts(&english).into_iter().map(|(t, ..)| t).find(|t| t.ends_with("Along the top")).expect("the measurement");
    let panel = (WINDOW_W - INSPECT_W)..=WINDOW_W;
    let texts = ["Measurements", measured.as_str(), "Dev resources", "Spec", "https://example.com/spec", "Width", "300", "Code", "Color format"];
    assert_texts_mirrored(&english, &mirrored, panel, &texts);
    // The label before its value, read from the right.
    let x = |t: &str| text_rects(&mirrored, t).into_iter().find(|r| r.max.x <= INSPECT_W).expect(t).center().x;
    assert!(x("Width") > x("300"));
}

/// The Code section's row: the language's menu (120 wide) at the row's start, the units' (px or
/// rem, 56 wide) after it; mirrored, both from the right, the units left of the language.
#[test]
fn the_inspect_code_controls_mirror() {
    let (english, mirrored) = (inspect(false), inspect(true));
    let lang = figcraft_engine::codegen::CodeLang::default().label();
    // The fields of the code row: the filled boxes on the line of its units' label.
    let controls = |shapes: &[egui::Shape], panel: std::ops::RangeInclusive<f32>| {
        let y = text_rects(shapes, "px").into_iter().find(|r| panel.contains(&r.center().x)).expect("the units' label").center().y;
        let field = |w: f32| {
            shapes
                .iter()
                .filter_map(|s| match s {
                    egui::Shape::Rect(r) if (r.rect.width() - w).abs() < 0.5 && r.rect.y_range().contains(y) => Some(r.rect),
                    _ => None,
                })
                .find(|r| panel.contains(&r.center().x))
                .unwrap_or_else(|| panic!("no {w}-wide field on the code row"))
        };
        (field(120.0), field(56.0))
    };
    let (en_lang, en_units) = controls(&english, (WINDOW_W - INSPECT_W)..=WINDOW_W);
    let (rtl_lang, rtl_units) = controls(&mirrored, 0.0..=INSPECT_W);
    for (en, rtl) in [(en_lang, rtl_lang), (en_units, rtl_units)] {
        assert!((en.min.x - (WINDOW_W - rtl.max.x)).abs() <= 1.0, "{en:?} in English, {rtl:?} mirrored");
        assert_eq!(en.min.y, rtl.min.y, "on the same line");
    }
    assert!(en_lang.max.x < en_units.min.x, "English: the language, then the units to its right");
    assert!(rtl_units.max.x < rtl_lang.min.x, "mirrored: the units left of the language");
    // Each label inside its own field.
    for (shapes, field, text) in [(&english, en_lang, lang), (&mirrored, rtl_lang, lang), (&english, en_units, "px"), (&mirrored, rtl_units, "px")] {
        assert!(text_rects(shapes, text).iter().any(|r| field.contains(r.center())), "{text:?} in {field:?}");
    }
}

/// The home screen of a first run.
fn first_run(mirrored: bool) -> Vec<egui::Shape> {
    let mut u = Ui::new(Session::empty());
    u.app.ui.mirrored = mirrored;
    for _ in 0..12 {
        u.frame(vec![]);
    }
    crate::live_tests::flat(&u.frame_output(vec![]).shapes)
}

/// Mirrored, the home screen's sidebar is on the right with its icons and labels from the right,
/// and the action cards, the Getting started tips and the template cards run from the right.
#[test]
fn the_home_screen_mirrors() {
    let (english, mirrored) = (first_run(false), first_run(true));
    let (first, second) = (figcraft_engine::templates::TEMPLATES[0].name, figcraft_engine::templates::TEMPLATES[1].name);
    assert_texts_mirrored(&english, &mirrored, 0.0..=240.0, &["Recents", "Online", "Templates", "Preferences"]);
    let main =
        ["Recents", "New design file", "Start from a blank canvas", "New board", "Getting started", "Draw a frame", "Add auto layout", first, second];
    assert_texts_mirrored(&english, &mirrored, 240.0..=WINDOW_W, &main);
    // Read from the right: the first card right of the second.
    let x = |t: &str| text_rects(&mirrored, t).into_iter().map(|r| r.center().x).fold(f32::MIN, f32::max);
    assert!(x("New design file") > x("New board") && x("Draw a frame") > x("Add auto layout") && x(first) > x(second));
}

/// The Templates section draws every card's picture in both directions: a mirrored row's cursor
/// reaches out to minus infinity on the left, so where the next card goes is taken from its right.
#[test]
fn template_pictures_load_in_a_mirrored_grid() {
    use crate::home::{Section, cached_thumbnails};
    use figcraft_engine::templates::TEMPLATES;
    for mirrored in [false, true] {
        let mut u = Ui::new(Session::empty());
        u.app.ui.mirrored = mirrored;
        u.app.ui.home_view.section = Section::Templates;
        for _ in 0..(TEMPLATES.len() + 12) {
            u.frame(vec![]);
        }
        assert_eq!(cached_thumbnails(&u.ctx, false).len(), TEMPLATES.len(), "mirrored: {mirrored}, every card has its picture");
    }
}

/// Click `p` with the primary button.
fn click_at(u: &mut Ui, p: egui::Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// The Templates section's kind filter reads from the right when mirrored ("All" at its right
/// end, the kinds to its left), and a click picks the option under it in both directions.
#[test]
fn the_template_kind_filter_mirrors() {
    use crate::home::Section;
    use figcraft_engine::templates::Kind;
    let first = Kind::ALL[0];
    let shapes = |mirrored: bool| {
        let mut u = Ui::new(Session::empty());
        u.app.ui.mirrored = mirrored;
        u.app.ui.home_view.section = Section::Templates;
        for _ in 0..4 {
            u.frame(vec![]);
        }
        let s = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        (u, s)
    };
    let ((_, english), (mut u, mirrored)) = (shapes(false), shapes(true));
    assert_texts_mirrored(&english, &mirrored, 240.0..=WINDOW_W, &["All", first.label()]);
    let at = |s: &[egui::Shape], t: &str| text_rects(s, t).into_iter().find(|r| r.center().x < WINDOW_W - 240.0).expect(t).center();
    assert!(at(&english, "All").x < at(&english, first.label()).x, "English: All first, from the left");
    assert!(at(&mirrored, "All").x > at(&mirrored, first.label()).x, "mirrored: All first, from the right");
    click_at(&mut u, at(&mirrored, first.label()));
    assert_eq!(u.app.ui.home_view.kind, Some(first), "the click picks the kind under it");
    click_at(&mut u, at(&mirrored, "All"));
    assert_eq!(u.app.ui.home_view.kind, None);
}

/// The recent files' grid-or-list buttons run from the right when mirrored (grid at the right
/// end, list to its left), each as far from the window's right edge as from its left in English,
/// and a click on one shows that view.
#[test]
fn the_recent_files_view_buttons_mirror() {
    use egui::accesskit::Role;
    let mut at = Vec::new();
    for mirrored in [false, true] {
        let (mut u, _) = recent_files(mirrored, false);
        let grid = crate::panel_width_tests::control(&mut u, Role::Button, "Show as grid").expect("the grid button");
        let list = crate::panel_width_tests::control(&mut u, Role::Button, "Show as list").expect("the list button");
        assert_eq!(grid.x > list.x, mirrored, "mirrored: {mirrored}, grid at {grid:?}, list at {list:?}");
        click_at(&mut u, list);
        assert_eq!(u.app.inspect()["homeRecents"]["view"], "list", "mirrored: {mirrored}, the list button shows the list");
        at.push((grid, list));
    }
    let ((en_grid, en_list), (rtl_grid, rtl_list)) = (at[0], at[1]);
    assert!((en_grid.x - (WINDOW_W - rtl_grid.x)).abs() <= 1.0 && (en_list.x - (WINDOW_W - rtl_list.x)).abs() <= 1.0, "{at:?}");
}

/// The home screen's recent files, as cards or as a list.
fn recent_files(mirrored: bool, list: bool) -> (Ui, Vec<egui::Shape>) {
    // A folder of files of its own per call: tests running side by side each delete and write
    // theirs.
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (mut u, _, _) = crate::home_recents_tests::home(&format!("mirror-{mirrored}-{list}-{call}"));
    u.app.ui.mirrored = mirrored;
    if list {
        let ctx = u.ctx.clone();
        crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"homeRecentsView": "list"})).unwrap();
    }
    // The files are read on a thread of their own: under load a card can still be a grey
    // placeholder after one settle, so wait (a while) for the names.
    let mut shapes = crate::home_recents_tests::settle(&mut u);
    for _ in 0..20 {
        if ["art", "pic"].iter().all(|n| crate::live_tests::has_text(&shapes, n)) {
            break;
        }
        shapes = crate::home_recents_tests::settle(&mut u);
    }
    (u, shapes)
}

#[test]
fn the_recent_file_cards_and_list_mirror() {
    for list in [false, true] {
        let ((_, english), (_, mirrored)) = (recent_files(false, list), recent_files(true, list));
        // (Not "Last modified": the sort menu's button says it too.)
        let texts: &[&str] =
            if list { &["Recent files", "Name", "art", "pic", "3 hours ago"] } else { &["Recent files", "art", "pic", "Edited just now"] };
        assert_texts_mirrored(&english, &mirrored, 240.0..=WINDOW_W, texts);
    }
}

/// A mirrored grid runs from the right: Left goes to the next card, Right back.
#[test]
fn the_arrows_follow_a_mirrored_grid() {
    use crate::home_recents_tests::press;
    use egui::Key;
    let (mut u, _) = recent_files(true, false);
    let on = |u: &Ui, name: &str| crate::a11y::focused_name(&u.ctx).starts_with(&format!("{name}, "));
    for _ in 0..40 {
        press(&mut u, Key::Tab);
        if on(&u, "art") {
            break;
        }
    }
    assert!(on(&u, "art"), "Tab reaches the first card");
    press(&mut u, Key::ArrowLeft);
    u.frame(vec![]);
    assert!(on(&u, "icon"), "{}", crate::a11y::focused_name(&u.ctx));
    press(&mut u, Key::ArrowRight);
    u.frame(vec![]);
    assert!(on(&u, "art"), "{}", crate::a11y::focused_name(&u.ctx));
}

/// The Online section with one shared file.
fn online(mirrored: bool) -> Vec<egui::Shape> {
    use crate::online_tests::{SERVER, harness, open, record};
    let (mut h, _) = harness(vec![record(SERVER, "a", true)]);
    h.app.ui.mirrored = mirrored;
    h.frames(2);
    open(&mut h);
    h.frames(3)
}

/// Mirrored, the Online list's title and rows run from the right.
#[test]
fn the_online_list_mirrors() {
    let (english, mirrored) = (online(false), online(true));
    assert_texts_mirrored(&english, &mirrored, 240.0..=WINDOW_W, &["Online files", "File a"]);
}

/// The Assets panel's x range: on the left after the rail, or mirrored on the right before it.
fn assets_panel(u: &Ui) -> (f32, f32) {
    let w = u.app.ui.left_width;
    if u.app.ui.mirrored { (WINDOW_W - layers::RAIL_WIDTH - w, WINDOW_W - layers::RAIL_WIDTH) } else { (layers::RAIL_WIDTH, layers::RAIL_WIDTH + w) }
}

/// A file with a component "Buttons/Primary" (a tile in the "Buttons" folder) and a paint style
/// "Brand", its Assets panel showing, mirrored or not.
fn assets_ui(mirrored: bool) -> Ui {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Buttons/Primary"})).unwrap();
    s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u.frame(vec![]);
    u
}

/// How far in from the Assets panel's start edge (its left, or its right when mirrored) `x` is.
fn from_start(u: &Ui, x: f32) -> f32 {
    let (left, right) = assets_panel(u);
    if u.app.ui.mirrored { right - x } else { x - left }
}

/// The near and far edges of `r`, measured from the panel's start edge.
fn span(u: &Ui, r: egui::Rect) -> (f32, f32) {
    let (a, b) = (from_start(u, r.min.x), from_start(u, r.max.x));
    (a.min(b), a.max(b))
}

/// The shapes of one frame, flattened.
fn painted_shapes(u: &mut Ui) -> Vec<egui::Shape> {
    u.frame(vec![]);
    crate::live_tests::flat(&u.frame_output(vec![]).shapes)
}

/// Where the first text `s` painted in the Assets panel starts, measured from the panel's start
/// edge, and its rectangle.
fn text_span(u: &Ui, shapes: &[egui::Shape], s: &str) -> (f32, egui::Rect) {
    let (left, right) = assets_panel(u);
    text_where(u, shapes, s, |t, r| t == s && (left..=right).contains(&r.min.x))
}

/// Where the first text `pick` accepts (given its text and rectangle) starts, measured from the
/// left panel's start edge, and its rectangle; `s` names it when there is none. The rectangle is
/// where the text shows, also for a right-aligned wrapped label, which hangs left of its position.
fn text_where(u: &Ui, shapes: &[egui::Shape], s: &str, pick: impl Fn(&str, egui::Rect) -> bool) -> (f32, egui::Rect) {
    let r = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some((t.galley.text(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => None,
        })
        .find(|(t, r)| pick(t, *r))
        .unwrap_or_else(|| panic!("no text {s:?} in the panel"))
        .1;
    (from_start(u, if u.app.ui.mirrored { r.max.x } else { r.min.x }), r)
}

/// What isn't text, narrower than `narrower_than`, painted across `y` in the start half of the
/// Assets panel (an icon, a swatch, a chevron), as one span from the panel's start edge.
fn marks_at(u: &Ui, shapes: &[egui::Shape], y: f32, narrower_than: f32) -> (f32, f32) {
    let (left, right) = assets_panel(u);
    let half = (right - left) / 2.0;
    let all = shapes
        .iter()
        .filter(|s| !matches!(s, egui::Shape::Text(_)))
        .map(egui::Shape::visual_bounding_rect)
        .filter(|r| r.is_positive() && r.y_range().contains(y) && r.width() < narrower_than && r.min.x >= left && r.max.x <= right)
        .filter(|r| span(u, *r).1 < half)
        .fold(egui::Rect::NOTHING, |a, r| a.union(r));
    assert!(all.is_positive(), "nothing painted at y {y}");
    span(u, all)
}

/// Positions in the Assets panel, each measured from the panel's start edge.
#[derive(Debug, PartialEq)]
struct AssetsLayout {
    search_field: (f32, f32),
    search_text: f32,
    libraries_button: f32,
    map_button: f32,
    folder_chevron: (f32, f32),
    folder_name: f32,
    tile: (f32, f32),
    tile_name: f32,
    style_swatch: (f32, f32),
    style_name: f32,
}

fn assets_layout(u: &mut Ui) -> AssetsLayout {
    let shapes = painted_shapes(u);
    let (search_text, hint) = text_span(u, &shapes, "Search assets");
    let field_fill = crate::theme::Tokens::get(&u.ctx).field;
    let rect_with = |pick: &dyn Fn(egui::Rect) -> bool| {
        shapes.iter().find_map(|s| match s {
            egui::Shape::Rect(r) if r.fill == field_fill && pick(r.rect) => Some(r.rect),
            _ => None,
        })
    };
    let search_field = span(u, rect_with(&|r| r.contains(hint.center())).expect("the search field"));
    let tile = span(u, rect_with(&|r| r.width() > 40.0 && (r.width() - r.height()).abs() < 0.5).expect("the component's tile"));
    let folder = crate::live_tests::texts(&shapes).into_iter().find(|(t, _, _)| t.ends_with("Buttons")).expect("the folder heading").0;
    let (folder_name, folder_rect) = text_span(u, &shapes, &folder);
    let folder_chevron = marks_at(u, &shapes, folder_rect.center().y, 20.0);
    let (tile_name, _) = text_span(u, &shapes, "Primary");
    let (style_name, brand) = text_span(u, &shapes, "Brand");
    let style_swatch = marks_at(u, &shapes, brand.center().y, 30.0);
    let libraries = crate::panel_width_tests::control(u, egui::accesskit::Role::Button, "Libraries").expect("the Libraries button");
    let map = crate::panel_width_tests::control(u, egui::accesskit::Role::Button, "Design system map").expect("the map button");
    AssetsLayout {
        search_field,
        search_text,
        libraries_button: from_start(u, libraries.x),
        map_button: from_start(u, map.x),
        folder_chevron,
        folder_name,
        tile,
        tile_name,
        style_swatch,
        style_name,
    }
}

/// The Assets panel mirrors: its rows start at the panel's right end, the search field (its
/// magnifier and text) reads from the right with the Libraries button at the row's left end,
/// folder chevrons, thumbnails and style swatches are on the start edge, and each is exactly as
/// far from it as in an English panel, which is as it was.
#[test]
fn the_assets_panel_mirrors_from_its_right_end() {
    let mut english = assets_ui(false);
    let ltr = assets_layout(&mut english);
    // English, from the panel's left edge (no frame stroke since #4329, matching `right_panel`):
    // the search field with its magnifier and hint, the design-system map and Libraries buttons
    // after it, the folder's chevron and name, the first tile and its name, the style's swatch and
    // name.
    let english_layout = AssetsLayout {
        search_field: (12.0, 167.0),
        search_text: 36.0,
        libraries_button: 213.0,
        map_button: 185.0,
        folder_chevron: (30.0, 36.0),
        folder_name: 45.0,
        tile: (16.0, 115.5),
        tile_name: 16.0,
        style_swatch: (15.0, 29.0),
        style_name: 40.0,
    };
    assert_eq!(ltr, english_layout);

    let mut arabic = assets_ui(true);
    let rtl = assets_layout(&mut arabic);
    assert_eq!(rtl, ltr, "mirrored, each as far from the right edge as it is from the left in English");
}

/// Dragging a tile of a mirrored Assets panel onto the canvas places an instance there, as in
/// English.
#[test]
fn a_mirrored_assets_tile_drags_onto_the_canvas() {
    for mirrored in [false, true] {
        let mut u = assets_ui(mirrored);
        let instances = |u: &Ui| u.app.session.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Instance { .. })).count();
        let shapes = painted_shapes(&mut u);
        let (_, name) = text_span(&u, &shapes, "Primary");
        let tile = name.center() - egui::vec2(0.0, 30.0);
        let canvas = u.app.canvas.rect.center();
        drag(&mut u, tile, canvas);
        assert_eq!(instances(&u), 1, "mirrored: {mirrored}, the drop places an instance");
    }
}

/// A row's end buttons go to its left end when mirrored: the "Library updates available"
/// banner's Review button, and in the libraries view an enabled library's Remove button (and
/// Back at the header's start), each as far from the panel's start edge as in English.
#[test]
fn mirrored_assets_rows_end_on_the_left() {
    use egui::accesskit::Role;
    let dir = std::env::temp_dir().join(format!("figcraft-mirror-assets-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Library.figcraft");
    let mut lib = Session::new();
    lib.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#0000FF"}]})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    // An English and a mirrored file using the library's style, which then gets a newer version.
    let sessions: Vec<Session> = (0..2)
        .map(|_| {
            let mut s = Session::new();
            let added = s.execute("library.add", &json!({"path": path.to_string_lossy()})).unwrap();
            let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
            s.execute("select.set", &json!({"ids": [r["id"]]})).unwrap();
            s.execute("library.applyStyle", &json!({"library": added["id"], "style": "Brand"})).unwrap();
            s
        })
        .collect();
    lib.execute("style.update", &json!({"style": "Brand", "value": "#00FF00"})).unwrap();
    lib.execute("library.publish", &json!({})).unwrap();
    lib.execute("file.save", &json!({})).unwrap();
    let mut placed = Vec::new();
    for (s, mirrored) in sessions.into_iter().zip([false, true]) {
        let mut u = Ui::new(s);
        u.app.ui.left_tab = crate::LeftTab::Assets;
        u.app.ui.mirrored = mirrored;
        u.frame(vec![]);
        let shapes = painted_shapes(&mut u);
        let (_, update) = text_span(&u, &shapes, "Review");
        let (title, _) = text_span(&u, &shapes, "Library updates available");
        let (_, right) = assets_panel(&u);
        let update_x = from_start(&u, update.center().x);
        assert_eq!(update.center().x < right - 120.0, mirrored, "mirrored: {mirrored}, Review at the banner's end");
        u.app.ui.libraries = true;
        u.frame(vec![]);
        let back = crate::panel_width_tests::control(&mut u, Role::Button, "Back to assets").expect("Back");
        let remove = crate::panel_width_tests::control(&mut u, Role::Button, "Remove library from this file").expect("Remove");
        let shapes = painted_shapes(&mut u);
        let (heading, _) = text_span(&u, &shapes, "Libraries");
        placed.push((title, update_x, from_start(&u, back.x), heading, from_start(&u, remove.x)));
    }
    assert_eq!(placed[1], placed[0], "mirrored, each as far from the right edge as it is from the left in English");
    assert!(placed[0].4 > placed[0].2 + 100.0, "Remove at the row's end, Back at the header's start: {:?}", placed[0]);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

/// A file with a saved version "Kickoff" and a branch "Experiment", its version history showing
/// in the left panel (where the Assets panel is, see [`assets_panel`]), mirrored or not; and the
/// version's id.
fn versions_ui(mirrored: bool) -> (Ui, String) {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    let v = s.execute("file.saveVersion", &json!({"name": "Kickoff"})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("branch.create", &json!({"name": "Experiment"})).unwrap();
    s.execute("doc.switch", &json!({"index": 0})).unwrap();
    let mut u = Ui::new(s);
    crate::versions::open(&mut u.app);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u.frame(vec![]);
    (u, v)
}

/// Where the first text starting with `s` painted in the version history (below its title)
/// starts, measured from the panel's start edge, and its rectangle.
fn history_text(u: &Ui, shapes: &[egui::Shape], s: &str) -> (f32, egui::Rect) {
    let (left, right) = assets_panel(u);
    let (_, title) = text_span(u, shapes, "Version history");
    text_where(u, shapes, s, |t, r| t.starts_with(s) && r.min.y > title.max.y && r.min.x >= left && r.max.x <= right)
}

/// Positions in the version history, each measured from the panel's start edge.
#[derive(Debug, PartialEq)]
struct VersionsLayout {
    title: f32,
    branch_name: f32,
    branch_state: f32,
    current: f32,
    version_name: f32,
    version_time: f32,
    version_menu: f32,
}

fn versions_layout(u: &mut Ui, version: &str) -> VersionsLayout {
    let shapes = painted_shapes(u);
    let (title, _) = text_span(u, &shapes, "Version history");
    let (version_name, name) = history_text(u, &shapes, "Kickoff");
    // Hovered, the row shows its More button.
    u.frame(vec![egui::Event::PointerMoved(name.center())]);
    let shapes = painted_shapes(u);
    let time = crate::comments::ago_long(u.app.session.ds().unwrap().versions[0].time);
    let more = u.ctx.read_response(egui::Id::unique(("version_more", version))).expect("the version's More button").rect;
    VersionsLayout {
        title,
        branch_name: history_text(u, &shapes, "Experiment").0,
        branch_state: history_text(u, &shapes, "Active").0,
        current: history_text(u, &shapes, "Current version").0,
        version_name,
        version_time: history_text(u, &shapes, &time).0,
        version_menu: from_start(u, more.center().x),
    }
}

/// The version history mirrors: the title, the branches' names and states, the timeline's rows
/// (names and times) run from the panel's right end and each row's More button is at its left
/// end, each as far from the start edge as in English; the row's menu reads from the right.
#[test]
fn the_version_history_mirrors_from_its_right_end() {
    let mut placed = Vec::new();
    for mirrored in [false, true] {
        let (mut u, version) = versions_ui(mirrored);
        let layout = versions_layout(&mut u, &version);
        assert!(layout.version_menu > layout.version_name + 100.0, "mirrored: {mirrored}, the menu at the row's end: {layout:?}");
        // The More menu's items start at the same edge: the left, or the right when mirrored.
        let more = u.ctx.read_response(egui::Id::unique(("version_more", version.as_str()))).unwrap().rect;
        u.button(more.center(), true);
        u.button(more.center(), false);
        u.frame(vec![]);
        let shapes = painted_shapes(&mut u);
        let item = |s: &str| {
            let (_, p, size) = crate::live_tests::texts(&shapes).into_iter().find(|(t, _, _)| t == s).unwrap_or_else(|| panic!("no menu item {s:?}"));
            egui::Rect::from_min_size(p, size)
        };
        let (restore, rename) = (item("Restore this version"), item("Rename"));
        let (shared, other) = if mirrored {
            ((restore.max.x - rename.max.x).abs(), rename.min.x - restore.min.x)
        } else {
            ((restore.min.x - rename.min.x).abs(), restore.max.x - rename.max.x)
        };
        assert!(shared < 0.5, "mirrored: {mirrored}, the items line up at the menu's start: {restore:?}, {rename:?}");
        assert!(other > 10.0, "mirrored: {mirrored}, the longer item reaches further toward the end");
        placed.push(layout);
    }
    assert_eq!(placed[1], placed[0], "mirrored, each as far from the right edge as it is from the left in English");
}

/// Where the version history's forms, buttons and folded lines are, each measured from the panel's
/// start edge: the empty history's note, the folded autosaves' line, the save form's Save and
/// Cancel, the delete confirmation's text, Delete and Cancel, and the new branch form's Create.
fn version_forms_layout(mirrored: bool) -> Vec<f32> {
    use egui::accesskit::Role;
    let button = |u: &mut Ui, label: &str| {
        let at = crate::panel_width_tests::control(u, Role::Button, label).unwrap_or_else(|| panic!("no {label} button"));
        from_start(u, at.x)
    };
    let mut s = Session::new();
    let mut u = Ui::new(Session::new());
    crate::versions::open(&mut u.app);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    let shapes = painted_shapes(&mut u);
    let mut placed = vec![history_text(&u, &shapes, "No saved versions").0];

    // Two autosaves, folded into one line, under a named version.
    for x in [0, 100] {
        s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 40, "height": 40})).unwrap();
        s.execute("version.autosave", &json!({})).unwrap();
    }
    let v = s.execute("file.saveVersion", &json!({"name": "Kickoff"})).unwrap()["id"].as_str().unwrap().to_string();
    u = Ui::new(s);
    crate::versions::open(&mut u.app);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    let shapes = painted_shapes(&mut u);
    placed.push(history_text(&u, &shapes, "2 autosave versions").0);

    crate::versions::start_save(&mut u.app);
    placed.extend([button(&mut u, "Save"), button(&mut u, "Cancel")]);

    u.app.ui.versions.form = None;
    u.app.ui.versions.confirm_delete = Some(v);
    let shapes = painted_shapes(&mut u);
    placed.extend([history_text(&u, &shapes, "Delete “Kickoff”").0, button(&mut u, "Delete"), button(&mut u, "Cancel")]);

    crate::versions::start_branch(&mut u.app);
    placed.push(button(&mut u, "Create"));
    placed
}

/// The version history's forms mirror with its rows: the empty history's note and the folded
/// autosaves start at the panel's right end, and the forms' buttons are at their rows' left end,
/// each as far from the right edge as in English.
#[test]
fn the_version_history_forms_mirror_from_its_right_end() {
    let (ltr, rtl) = (version_forms_layout(false), version_forms_layout(true));
    assert!(ltr[2] > ltr[3], "the primary button at the row's end, Cancel before it: {ltr:?}");
    for (a, b) in ltr.iter().zip(&rtl) {
        assert!((a - b).abs() < 1.0, "mirrored, each as far from the right edge as from the left in English: {ltr:?}, {rtl:?}");
    }
}

/// A file with a red rectangle selected and one recent colour; with `image`, an image fill over
/// it. The colour picker open on its top fill, mirrored or not.
fn picker_ui(mirrored: bool, image: bool) -> Ui {
    use base64::Engine as _;
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100, "props": {"fill": "#FF0000"}})).unwrap();
    let id = figcraft_doc::NodeId(r["id"].as_u64().unwrap());
    if image {
        let png = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 0, 0, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        png.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
        s.execute("image.place", &json!({"data": data, "target": id, "mode": "fit"})).unwrap();
    }
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    s.recent_colors.push(figcraft_color::Color::from_hex("#00FF00").unwrap());
    let mut u = Ui::new(s);
    u.app.ui.mirrored = mirrored;
    u.app.ui.picker = Some(crate::colorpicker::PickerTarget::Paint { fills: true, index: usize::from(image), ids: vec![id] });
    for _ in 0..4 {
        u.frame(vec![]);
    }
    u
}

/// One accessible control inside a popover: its role, name and value, and where it is, measured
/// from the popover's start edge (its left, or its right when mirrored) and from its top.
type Placed = (String, (f32, f32), (f32, f32));

/// Every accessible control inside the popover `area` (bar its title row), in a stable order.
/// Left out: the window's own buttons that happen to be under the popover, and text runs (each
/// repeats a label's place, a fraction of a point off where it is right-aligned). A number field
/// is placed by its field: its text box is inset 6 from the field's left in either direction, as
/// in the Design panel's fields.
fn placed_in(u: &mut Ui, area: egui::Id) -> (egui::Rect, Vec<Placed>) {
    use egui::accesskit::Role;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let rect = u.ctx.memory(|m| m.area_rect(area)).expect("the popover is open");
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let round = |v: f32| (v * 2.0).round() / 2.0;
    let mut placed: Vec<Placed> = nodes
        .iter()
        .map(|(_, n)| n)
        .filter_map(|n| {
            let b = n.bounds()?;
            let (mut x0, x1, y0, y1) = (b.x0 as f32, b.x1 as f32, b.y0 as f32, b.y1 as f32);
            let inside = x0 >= rect.min.x && x1 <= rect.max.x && y0 >= rect.min.y + 40.0 && y1 <= rect.max.y;
            // The popover's own frame and whatever spans it.
            let whole = x1 - x0 >= rect.width() - 1.0;
            let window = matches!(n.label(), Some("Help and resources" | "Inspect"));
            if !inside || whole || window || n.role() == Role::TextRun || (n.label().is_none() && n.value().is_none()) {
                return None;
            }
            if n.role() == Role::SpinButton {
                x0 -= 6.0;
            }
            let (a, z) = if u.app.ui.mirrored { (rect.max.x - x1, rect.max.x - x0) } else { (x0 - rect.min.x, x1 - rect.min.x) };
            let key = format!("{:?} {:?} {:?}", n.role(), n.label(), n.value());
            Some((key, (round(a), round(z)), (round(y0 - rect.min.y), round(y1 - rect.min.y))))
        })
        .collect();
    placed.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    (rect, placed)
}

/// The Arabic catalog's translation of `key`, or `key` itself where it has none (as the UI shows
/// it). Read from the catalog, not by switching the UI language, which is shared by the tests that
/// run beside this one.
fn arabic(key: &'static str) -> &'static str {
    use crate::i18n::{Forms, Text};
    let ar = crate::i18n::languages().iter().find(|l| l.code == "ar").expect("the Arabic catalog");
    ar.ui().iter().find(|(k, _)| *k == key).map_or(key, |(_, t)| match t {
        Text::Plain(s) | Text::Plural(Forms { other: s, .. }) => s,
    })
}

/// A context drawing the UI fonts with the built-in Noto Sans Arabic, or `None` (said, and failing
/// where the fonts are required) in a build without craft-fonts, as the bidi tests do: a system
/// face's widths would prove nothing about what ships.
fn arabic_fonts() -> Option<egui::Context> {
    if !figcraft_text::CRAFT_FONTS.iter().any(|f| f.family == "Noto Sans Arabic" && f.style == "Regular") {
        assert!(option_env!("CRAFT_FONTS_REQUIRED").is_none(), "the required craft-fonts input must include Noto Sans Arabic Regular");
        eprintln!("optional craft-fonts input absent: the Arabic picker labels were not measured");
        return None;
    }
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx, false, 0);
    ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
    Some(ctx)
}

/// The picker's translated Arabic labels fit it: each image adjustment's label in the column the
/// sliders line up after, with its slider still inside the picker; the Reset button beside the
/// presets dropdown inside the picker's 8-point end margin (the dropdown elides instead); the
/// gradient stop's buttons each on a row, wrapping when together they don't fit. English keeps its
/// 72-point column, 152-point dropdown and one row of stop buttons.
#[test]
fn the_colour_pickers_arabic_labels_fit_it() {
    use crate::colorpicker::{adjustment_label_width, buttons_fit, presets_width};
    let Some(ctx) = arabic_fonts() else { return };
    // The picker's rows: 240 wide, their controls 16 in from the start edge.
    let row = 240.0 - 16.0;
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
        let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), crate::theme::regular(11.0), egui::Color32::WHITE).size().x;
        let gap = ui.spacing().item_spacing.x;
        let adjustments = ["Exposure", "Contrast", "Saturation", "Temperature", "Tint", "Highlights", "Shadows"];
        assert_eq!(adjustment_label_width(ui, &adjustments), 72.0, "English keeps its column");
        assert_eq!(presets_width(ui, row, "Reset"), 152.0, "English keeps its dropdown");
        let translated: Vec<&str> = adjustments.iter().map(|k| arabic(k)).collect();
        let column = adjustment_label_width(ui, &translated);
        for label in &translated {
            assert!(width(label) <= column, "{label:?} fits its column ({column})");
        }
        assert!(column + gap + ui.spacing().slider_width <= row - crate::widgets::PAD_RIGHT, "the sliders stay inside the picker");
        let reset = arabic("Reset");
        let presets = presets_width(ui, row, reset);
        assert!(presets + gap + width(reset) + 24.0 <= row - crate::widgets::PAD_RIGHT, "{reset:?} beside a {presets}-wide dropdown");
        // The gradient stop's buttons: on one row in English; translated, each fits a row, so
        // when together they don't, they wrap.
        let stops = ["Remove stop", "Flip", "Rotate 90°"];
        assert!(buttons_fit(ui, row, &stops), "English keeps the stop's buttons on one row");
        for k in stops {
            assert!(buttons_fit(ui, row, &[arabic(k)]), "{:?} fits a row", arabic(k));
        }
    });
    out.textures_delta.clear();
}

/// A combo box's centre, by the value it shows.
fn combo_at(u: &mut Ui, value: &str) -> egui::Pos2 {
    combo_rect(u, value).center()
}

/// A combo box's rectangle, by the value it shows.
fn combo_rect(u: &mut Ui, value: &str) -> egui::Rect {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == egui::accesskit::Role::ComboBox && n.value() == Some(value))
        .unwrap_or_else(|| panic!("no dropdown showing {value:?}"));
    let b = n.bounds().expect("bounds");
    egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))
}

/// Inside the picker's dropdown showing `value`, measured from the dropdown's start edge (its
/// left, or its right when mirrored): where its label starts, and the centres of its icon and
/// chevron, nearest first.
fn dropdown_inside(u: &mut Ui, value: &str) -> (f32, Vec<f32>) {
    let field = combo_rect(u, value);
    let mirrored = u.app.ui.mirrored;
    let from_start = |x: f32| if mirrored { field.max.x - x } else { x - field.min.x };
    let shapes = painted_shapes(u);
    let label = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == value => Some(t.galley.rect.translate(t.pos.to_vec2())),
            _ => None,
        })
        .find(|r| field.contains(r.center()))
        .unwrap_or_else(|| panic!("no label {value:?} in its dropdown"));
    let mut marks: Vec<f32> = shapes
        .iter()
        .filter(|s| !matches!(s, egui::Shape::Text(_)))
        .map(egui::Shape::visual_bounding_rect)
        .filter(|r| r.is_positive() && r.width() < 20.0 && field.contains(r.center()))
        .map(|r| from_start(r.center().x))
        .collect();
    marks.sort_by(f32::total_cmp);
    marks.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    (from_start(if mirrored { label.max.x } else { label.min.x }), marks)
}

/// The picker's dropdowns mirror inside too: mirrored, the gradient type's label and the colour
/// model's label read from the right, with the chevron at the left end, each as far from the
/// right edge as it is from the left in English.
#[test]
fn a_mirrored_pickers_dropdowns_read_from_the_right_inside() {
    let mut measured = Vec::new();
    for mirrored in [false, true] {
        let mut u = picker_ui(mirrored, false);
        let hex = dropdown_inside(&mut u, "Hex");
        let gradient_tab = crate::panel_width_tests::control(&mut u, egui::accesskit::Role::Button, "Gradient").expect("the Gradient tab");
        click_at(&mut u, gradient_tab);
        let linear = dropdown_inside(&mut u, "Linear");
        measured.push([linear, hex]);
    }
    let (english, arabic) = (&measured[0], &measured[1]);
    for ((label_en, marks_en), (label_ar, marks_ar)) in english.iter().zip(arabic) {
        assert!((label_en - label_ar).abs() <= 1.0, "the label starts {label_en} in from the start edge in English, {label_ar} mirrored");
        assert_eq!(marks_en.len(), marks_ar.len(), "the same icon and chevron: {marks_en:?} and {marks_ar:?}");
        for (a, b) in marks_en.iter().zip(marks_ar) {
            assert!((a - b).abs() <= 1.0, "icon and chevron as far from the start edge: {marks_en:?} and {marks_ar:?}");
        }
    }
    // The gradient type dropdown: label at the start, chevron at the far end of the 100 pt field.
    let (label, marks) = &english[0];
    assert!(!marks.is_empty() && *marks.last().unwrap() > *label && *marks.last().unwrap() > 80.0, "chevron {marks:?}, label {label}");
}

/// Mirrored, the paint-type tabs are placed from the right but still read first to last: Solid,
/// at the right end, comes before Pattern for a screen reader and the Tab key.
#[test]
fn mirrored_tabs_keep_their_reading_order() {
    for mirrored in [false, true] {
        let mut u = picker_ui(mirrored, false);
        u.ctx.enable_accesskit();
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let id = |label: &str| nodes.iter().find(|(_, n)| n.label() == Some(label)).map(|(id, _)| *id).expect(label);
        let (solid, pattern) = (id("Solid"), id("Pattern"));
        let parent = nodes.iter().map(|(_, n)| n.children()).find(|c| c.contains(&solid) && c.contains(&pattern)).expect("the tabs' row");
        let at = |id| parent.iter().position(|c| *c == id).unwrap();
        assert!(at(solid) < at(pattern), "mirrored: {mirrored}, Solid is read before Pattern");
        let x = |id| nodes.iter().find(|(i, _)| *i == id).and_then(|(_, n)| n.bounds()).map(|b| b.x0).unwrap();
        assert_eq!(x(solid) > x(pattern), mirrored, "mirrored: {mirrored}, Solid at the start edge");
    }
}

/// A saved image preset in the presets menu mirrors: its name starts as far from the row's right
/// edge as from its left in English, and its Delete button is at the row's left end, where a click
/// deletes it.
#[test]
fn a_saved_image_preset_reads_from_the_right_when_mirrored() {
    let mut starts = Vec::new();
    for mirrored in [false, true] {
        let mut u = picker_ui(mirrored, true);
        u.app.run("image.savePreset", json!({"name": "Studio look", "filters": {"temperature": 0.4}}));
        let presets = combo_at(&mut u, "No preset");
        crate::export_preview_tests::click(&mut u, presets);
        // Past the menu's opening animation.
        for t in 1..4 {
            u.advance_clock(f64::from(t));
            u.frame(vec![]);
        }
        let shapes = painted_shapes(&mut u);
        let name = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "Studio look" => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .expect("the saved preset in the menu");
        // Hovered, the row shows its highlight (26 tall; faded while the menu opens): the row's
        // extent.
        u.frame(vec![egui::Event::PointerMoved(name.center())]);
        let row = painted_shapes(&mut u)
            .iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if (r.rect.height() - 26.0).abs() < 0.5 && r.fill.a() > 0 && r.rect.contains(name.center()) => Some(r.rect),
                _ => None,
            })
            .expect("the preset's row");
        starts.push(if mirrored { row.max.x - name.max.x } else { name.min.x - row.min.x });
        // The Delete button, 14 in from the row's end: its right, or its left when mirrored.
        let delete = pos2(if mirrored { row.min.x + 14.0 } else { row.max.x - 14.0 }, row.center().y);
        u.frame(vec![egui::Event::PointerMoved(delete)]);
        crate::export_preview_tests::click(&mut u, delete);
        u.frame(vec![]);
        assert!(u.app.session.doc().unwrap().image_presets.is_empty(), "mirrored: {mirrored}, Delete removes the preset");
    }
    assert!((starts[0] - starts[1]).abs() <= 1.0, "the name as far from the row's start edge: {starts:?}");
}

/// Where the control named `label` is, from the start edge.
fn span_of(placed: &[Placed], label: &str) -> (f32, f32) {
    placed.iter().find(|(k, ..)| k.contains(&format!("{label:?}"))).unwrap_or_else(|| panic!("no {label:?} in {placed:#?}")).1
}

/// The same controls in `rtl` as in `ltr`, each as far from the right edge as it is from the left
/// in English and at the same height, within a point: text widths are fractional and a control
/// placed from the right snaps to the pixel grid from the other side.
fn assert_mirrored(rtl: &[Placed], ltr: &[Placed]) {
    let keys = |p: &[Placed]| p.iter().map(|(k, ..)| k.clone()).collect::<Vec<_>>();
    assert_eq!(keys(rtl), keys(ltr), "the same controls mirrored as in English");
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() <= 1.0 && (a.1 - b.1).abs() <= 1.0;
    for (r, l) in rtl.iter().zip(ltr) {
        assert!(near(r.1, l.1) && near(r.2, l.2), "{}: mirrored at {:?} {:?}, English at {:?} {:?}", l.0, r.1, r.2, l.1, l.2);
    }
}

/// The colour picker mirrors: with the window mirrored each of its controls (the paint-type tabs,
/// the blend mode button, the colour model dropdown, the value and opacity fields, the eyedropper,
/// the recent swatches) is as far from the picker's right edge as it is from the left in English,
/// so the tabs read from the right (Solid first); the hue strip still runs from red on the left.
#[test]
fn the_colour_picker_reads_from_the_right_when_mirrored() {
    let mut english = picker_ui(false, false);
    let (_, ltr) = placed_in(&mut english, crate::colorpicker::window_id());
    let mut arabic = picker_ui(true, false);
    let (rect, rtl) = placed_in(&mut arabic, crate::colorpicker::window_id());
    for label in ["Solid", "Gradient", "Image", "Pattern", "Blend mode: Normal", "Pick color (I)", "Hex"] {
        span_of(&ltr, label);
    }
    assert_mirrored(&rtl, &ltr);
    // In English the tabs start with Solid on the left; mirrored, on the right.
    assert!(span_of(&ltr, "Solid").0 < span_of(&ltr, "Pattern").0);
    let eyedropper = span_of(&rtl, "Pick color (I)");
    assert!(eyedropper.1 < rect.width() / 2.0, "the eyedropper at the right: {eyedropper:?}");
    // The hue strip is a scale of values: red (hue 0) stays at its left end.
    let shapes = crate::live_tests::flat(&arabic.frame_output(vec![]).shapes);
    let hue = shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Mesh(m)
                if m.texture_id == egui::TextureId::default()
                    && m.vertices.len() > 12
                    && rect.contains_rect(m.calc_bounds())
                    && (m.calc_bounds().height() - 12.0).abs() < 1.0
                    && m.vertices.iter().any(|v| v.color.g() > 200) =>
            {
                Some(m.clone())
            }
            _ => None,
        })
        .expect("the hue strip");
    let leftmost = hue.vertices.iter().min_by(|a, b| a.pos.x.total_cmp(&b.pos.x)).unwrap();
    let rightmost = hue.vertices.iter().max_by(|a, b| a.pos.x.total_cmp(&b.pos.x)).unwrap();
    assert!(leftmost.pos.x < rightmost.pos.x, "hue 0 on the left");
    assert!(leftmost.color.r() > 200 && leftmost.color.g() < 60 && leftmost.color.b() < 60, "red at the left end: {:?}", leftmost.color);
}

/// The Image tab's controls (Upload, the fill mode, Rotate, the presets and Reset) mirror too.
#[test]
fn the_colour_pickers_image_tab_reads_from_the_right_when_mirrored() {
    let mut english = picker_ui(false, true);
    let (_, ltr) = placed_in(&mut english, crate::colorpicker::window_id());
    let mut arabic = picker_ui(true, true);
    let (_, rtl) = placed_in(&mut arabic, crate::colorpicker::window_id());
    for label in ["Upload from computer", "Rotate 90°", "Reset"] {
        span_of(&ltr, label);
    }
    assert_mirrored(&rtl, &ltr);
}

/// The fill's style picker lists paint styles and colour variables from the right when mirrored:
/// its Create button at the left end, and each folder's, style's and variable's name starting as
/// far from the right edge as it does from the left in English.
#[test]
fn the_paint_style_and_variable_lists_read_from_the_right_when_mirrored() {
    let mut measured = Vec::new();
    for mirrored in [false, true] {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
        s.execute("select.set", &json!({"ids": [r["id"]]})).unwrap();
        s.execute("style.create", &json!({"type": "paint", "name": "Brand/Ocean", "value": "#0D99FF"})).unwrap();
        s.execute("variable.createCollection", &json!({"name": "Tokens"})).unwrap();
        s.execute("variable.create", &json!({"collection": "Tokens", "name": "accent", "type": "color", "value": "#FF8800"})).unwrap();
        let mut u = Ui::new(s);
        u.app.ui.mirrored = mirrored;
        crate::style_picker::open_for_selection(&mut u.app, crate::style_picker::StyleSlot::Fill, None);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let (rect, placed) = placed_in(&mut u, egui::Id::unique("style_picker_area"));
        let shapes = painted_shapes(&mut u);
        let from_start = |r: egui::Rect| if mirrored { rect.max.x - r.max.x } else { r.min.x - rect.min.x };
        // Where the text `s` is painted (its galley's own rectangle, which a right-aligned label
        // offsets from its position).
        let text = |s: &str| {
            let r = shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(t) if t.galley.text() == s => Some(t.galley.rect.translate(t.pos.to_vec2())),
                    _ => None,
                })
                .filter(|r| rect.contains(r.center()))
                .unwrap_or_else(|| panic!("no text {s:?} in the style picker"));
            from_start(r)
        };
        let create = span_of(&placed, "Create style");
        measured.push([create.0, create.1, text("Brand"), text("Ocean"), text("Tokens"), text("accent")]);
    }
    let (english, arabic) = (measured[0], measured[1]);
    // Within a point: a label's text, right-aligned, can land on a half point.
    let same = english.iter().zip(arabic).all(|(a, b)| (a - b).abs() <= 1.0);
    assert!(same, "mirrored, each as far from the right edge as it is from the left in English: {english:?} and {arabic:?}");
    assert!(english[0] > english[3], "Create at the row's end, past the names: {english:?}");
}
