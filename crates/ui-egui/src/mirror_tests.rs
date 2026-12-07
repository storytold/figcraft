//! A right-to-left UI language mirrors the window, driven through egui headless: the icon rail
//! and the layers panel go on the right, the Design panel on the left, their edges still size them
//! (now dragged the other way) and the widths are the same preferences; egui's own chrome (scroll
//! bars, submenus) mirrors with it, and an English window is as it was.

use egui::pos2;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::{PANEL_DEFAULT, layers};

const WINDOW_W: f32 = 1440.0;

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
fn text_rects(shapes: &[egui::Shape], text: &str) -> Vec<egui::Rect> {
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
    let (_, p, size) = crate::live_tests::texts(shapes)
        .into_iter()
        .find(|(t, p, _)| t == s && (left..=right).contains(&p.x))
        .unwrap_or_else(|| panic!("no text {s:?} in the panel"));
    let r = egui::Rect::from_min_size(p, size);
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
    AssetsLayout {
        search_field,
        search_text,
        libraries_button: from_start(u, libraries.x),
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
    // English, from the panel's left edge (its 1 pt border first), as before: the search field
    // with its magnifier and hint, the Libraries button after it, the folder's chevron and name,
    // the first tile and its name, the style's swatch and name.
    let english_layout = AssetsLayout {
        search_field: (13.0, 194.0),
        search_text: 37.0,
        libraries_button: 212.0,
        folder_chevron: (19.0, 25.0),
        folder_name: 34.0,
        tile: (17.0, 115.5),
        tile_name: 17.0,
        style_swatch: (16.0, 30.0),
        style_name: 41.0,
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
/// banner's Update button, and in the libraries view an enabled library's Remove button (and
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
        let (_, update) = text_span(&u, &shapes, "Update");
        let (title, _) = text_span(&u, &shapes, "Library updates available");
        let (_, right) = assets_panel(&u);
        let update_x = from_start(&u, update.center().x);
        assert_eq!(update.center().x < right - 120.0, mirrored, "mirrored: {mirrored}, Update at the banner's end");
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
