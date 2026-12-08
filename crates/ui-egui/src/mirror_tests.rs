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
