//! Boards in the UI, drawn headless: the board toolbar (its flyouts pick a tool with a colour, a
//! shape or a stamp; the Design panel's button), the right panel hidden until asked for, the bar
//! over the selection (colours, shapes, text sizes, connector style, also with layers that aren't
//! board objects selected, never on a file you can only view), the home screen's New board card,
//! and the marks design files and boards get.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, pos2};
use figcraft_doc::{BoardItem, BoardShape, FileKind, NodeId, Routing, Stamp, board_color};
use figcraft_engine::Session;
use figcraft_engine::tools::ToolId;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};
use crate::shortcuts_tests::press;

pub(crate) fn click(u: &mut Ui, p: Pos2) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// The app on a new board.
pub(crate) fn board() -> Ui {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u
}

/// The board toolbar pill on screen.
fn pill(u: &Ui) -> Rect {
    crate::toolbar::pill_rect(u.app.canvas.rect, crate::toolbar::bar_width(&u.app))
}

/// The left edge of board toolbar group `i` (button 32 wide, a 16-wide caret 2 after it on the
/// groups with flyouts, 8 between): move, ink, sticky, shapes, connector, text and code, section,
/// stamp, comment.
fn group_x(u: &Ui, i: usize) -> f32 {
    const WIDTHS: [f32; 9] = [58.0, 58.0, 58.0, 58.0, 40.0, 58.0, 40.0, 58.0, 40.0];
    pill(u).min.x + 8.0 + WIDTHS.iter().take(i).sum::<f32>()
}

/// Open group `i`'s flyout from its caret and click option `n` in it (a row of 32-wide cells, 4
/// apart, 8 in from the flyout's edge, the flyout's bottom 8 above the pill).
fn pick_option(u: &mut Ui, i: usize, n: usize, of: usize) {
    let caret = pos2(group_x(u, i) + 42.0, pill(u).center().y);
    click(u, caret);
    // Rows of up to eight, the last one just above the toolbar.
    let (row, col, rows) = (n / 8, n % 8, of.div_ceil(8));
    let at = pos2(group_x(u, i) + 8.0 + col as f32 * 36.0 + 16.0, pill(u).min.y - 8.0 - 24.0 - (rows - 1 - row) as f32 * 36.0);
    click(u, at);
}

/// Whether the bar over the selection showed in the last frame.
fn bar_shown(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.areas().visible_last_frame(&egui::LayerId::new(egui::Order::Middle, egui::Id::unique("board_bar"))))
}

/// The bar over the selection, when it shows.
fn bar(u: &Ui) -> Option<Rect> {
    bar_shown(&u.ctx).then(|| u.ctx.memory(|m| m.area_rect(egui::Id::unique("board_bar")))).flatten()
}

#[test]
fn the_board_toolbar_picks_tools_with_their_colours_shapes_and_stamps() {
    let mut u = board();
    pick_option(&mut u, 2, 5, figcraft_doc::BOARD_COLORS.len());
    assert_eq!(u.app.session.tool.tool, ToolId::Sticky);
    assert_eq!(Some(u.app.session.tool.board.sticky), board_color("blue"));
    pick_option(&mut u, 3, 3, BoardShape::ALL.len());
    assert_eq!((u.app.session.tool.tool, u.app.session.tool.board.shape), (ToolId::BoardShape, BoardShape::Diamond));
    // The shapes wrap into rows: one from the second.
    let star = BoardShape::ALL.iter().position(|b| *b == BoardShape::Star).unwrap();
    pick_option(&mut u, 3, star, BoardShape::ALL.len());
    assert_eq!(u.app.session.tool.board.shape, BoardShape::Star);
    pick_option(&mut u, 7, 1, Stamp::ALL.len());
    assert_eq!((u.app.session.tool.tool, u.app.session.tool.board.stamp), (ToolId::Stamp, Stamp::Heart));
    // The connector's button picks it; the ink group's flyout lists the marker's siblings.
    let connector = pos2(group_x(&u, 4) + 16.0, pill(&u).center().y);
    click(&mut u, connector);
    assert_eq!(u.app.session.tool.tool, ToolId::Connector);
    let ink_caret = pos2(group_x(&u, 1) + 42.0, pill(&u).center().y);
    click(&mut u, ink_caret);
    assert_eq!(u.app.ui.tool_flyout, Some("ink"));
}

#[test]
fn a_boards_design_panel_opens_when_asked_for_and_prototyping_is_not_offered() {
    let mut u = board();
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.frame(vec![]);
    assert_eq!(u.app.ui.right_tab, crate::RightTab::Design, "boards have no Prototype tab");
    let canvas = u.app.canvas.rect;
    assert!(canvas.max.x > 1400.0, "no right panel: the canvas reaches the window's edge ({canvas:?})");
    // The Design panel's button at the pill's right end.
    let p = pill(&u);
    click(&mut u, pos2(p.max.x - 8.0 - 16.0, p.center().y));
    assert!(u.app.ui.board_panel);
    u.frame(vec![]);
    assert!(u.app.canvas.rect.max.x < canvas.max.x - 200.0, "the panel takes its room");
    // On a design file the panel shows whatever was asked for a board.
    u.app.run("file.new", json!({}));
    u.app.run("view.design", json!({}));
    u.frame(vec![]);
    assert!(u.app.ui.board_panel, "view.design on a design file doesn't toggle the board's panel");
}

#[test]
fn the_selection_bar_recolours_reshapes_and_restyles() {
    let mut u = board();
    let shape = id(&u.app.session.execute("board.shape", &json!({"x": 0, "y": 0, "shape": "rectangle", "text": "Hi"})).unwrap());
    let section = id(&u.app.session.execute("node.create", &json!({"type": "section", "x": 0, "y": 400, "width": 200, "height": 200})).unwrap());
    // A section selected with it (no board object) leaves the bar for the shape.
    u.app.session.execute("select.set", &json!({"ids": [shape, section]})).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    let r = bar(&u).expect("the bar shows");
    let cy = r.center().y;
    // Swatch 5 (blue): 8 in, 24 apart, 20 wide.
    click(&mut u, pos2(r.min.x + 8.0 + 5.0 * 24.0 + 10.0, cy));
    let outline = u.app.session.doc().unwrap().node(shape).unwrap().children[0];
    assert_eq!(u.app.session.doc().unwrap().node(outline).unwrap().fills[0].solid_color(), board_color("blue"));
    // Text size L: after the colours (208) and the shape menu (52), the third of the 30-wide cells.
    let r = bar(&u).unwrap();
    click(&mut u, pos2(r.min.x + 208.0 + 52.0 + 2.0 * 30.0 + 14.0, cy));
    let text = figcraft_engine::board::text_of(u.app.session.doc().unwrap(), shape).unwrap();
    assert_eq!(u.app.session.doc().unwrap().node(text).unwrap().kind.text().unwrap().style.font_size, 24.0);
    // The shape menu is a grid of the outlines, named for hover and screen readers.
    u.ctx.enable_accesskit();
    let r = bar(&u).unwrap();
    click(&mut u, pos2(r.min.x + 208.0 + 20.0, cy));
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    for b in BoardShape::ALL {
        assert!(nodes.iter().any(|(_, n)| n.label() == Some(b.label())), "{} in the menu", b.label());
    }
    let cell = nodes.iter().find(|(_, n)| n.label() == Some("Ellipse")).and_then(|(_, n)| n.bounds()).unwrap();
    click(&mut u, pos2(((cell.x0 + cell.x1) / 2.0) as f32, ((cell.y0 + cell.y1) / 2.0) as f32));
    assert_eq!(u.app.session.doc().unwrap().node(shape).unwrap().board, Some(BoardItem::Shape { shape: BoardShape::Ellipse }));
}

#[test]
fn the_selection_bar_sets_a_connectors_style_and_offers_nothing_for_a_stamp() {
    let mut u = board();
    let a = u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap()["id"].clone();
    let b = u.app.session.execute("board.sticky", &json!({"x": 400, "y": 300})).unwrap()["id"].clone();
    let c = id(&u.app.session.execute("board.connector", &json!({"from": a, "to": b, "style": "elbow"})).unwrap());
    u.frame(vec![]);
    u.frame(vec![]);
    let r = bar(&u).expect("the bar shows for a connector");
    let cy = r.center().y;
    // After the colours and the colour wheel (232): Straight, Elbow, Curved, 30 apart.
    click(&mut u, pos2(r.min.x + 232.0 + 14.0, cy));
    let routing = |u: &Ui| match &u.app.session.doc().unwrap().node(c).unwrap().board {
        Some(BoardItem::Connector(k)) => k.routing,
        _ => panic!("not a connector"),
    };
    assert_eq!(routing(&u), Routing::Straight);
    let r = bar(&u).unwrap();
    click(&mut u, pos2(r.min.x + 232.0 + 60.0 + 14.0, cy));
    assert_eq!(routing(&u), Routing::Curved);
    // Nothing is offered while a stamp alone is selected: it takes neither colour nor style.
    let st = id(&u.app.session.execute("board.stamp", &json!({"x": 900, "y": 0, "stamp": "star"})).unwrap());
    u.app.session.execute("select.set", &json!({"ids": [st]})).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(bar(&u).is_none());
}

#[test]
fn a_board_you_only_view_offers_no_bar() {
    let (mut h, _) = crate::live_tests::Harness::new();
    h.app.session.execute("file.newBoard", &json!({})).unwrap();
    let st = id(&h.app.session.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap());
    h.frames(2);
    assert!(bar_shown(&h.ctx), "the bar shows for the selected sticky");
    crate::live_server_tests::joined(&mut h, figcraft_engine::live::Access::View);
    h.app.session.execute("select.set", &json!({"ids": [st]})).unwrap();
    h.frames(2);
    assert!(h.app.session.active_read_only().is_some());
    assert!(!bar_shown(&h.ctx), "view only: nothing to edit");
}

#[test]
fn the_home_screen_makes_boards_and_marks_files_by_kind() {
    let mut u = Ui::new(Session::empty());
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "New board"));
    assert_eq!(u.app.session.doc().unwrap().kind, FileKind::Board);
    assert_eq!(crate::icons::file_mark(FileKind::Board), crate::icons::Icon::Board);
    assert_eq!(crate::icons::file_mark(FileKind::Design), crate::icons::Icon::PenNib);
}

#[test]
fn a_stamp_shows_who_placed_it_on_hover() {
    let mut s = Session::new();
    s.prefs.user_name = "Grace".into();
    s.execute("file.newBoard", &json!({})).unwrap();
    s.execute("board.stamp", &json!({"x": 100, "y": 100, "stamp": "check"})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    let at = u.app.to_screen(100.0, 100.0);
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame(vec![Event::PointerMoved(at + egui::vec2(1.0, 0.0))]);
    let shapes = flat(&u.frame_output(vec![Event::PointerMoved(at + egui::vec2(1.0, 1.0))]).shapes);
    assert!(has_text(&shapes, "Grace"), "the placer's name beside the pointer");
}

#[test]
fn the_next_sticky_from_the_keyboard_goes_on_typing() {
    let mut u = board();
    u.app.run("board.sticky", json!({"x": 0, "y": 0}));
    // Shift+Cmd/Ctrl+Enter runs it from the menu layer, asking to type in the new one.
    crate::menus::invoke(&mut u.app, "board.nextSticky");
    let doc = u.app.session.doc().unwrap();
    let te = u.app.session.ds().unwrap().text_edit.clone().expect("typing in the new sticky");
    let owner = figcraft_engine::board::owner_of_text(doc, te.id).unwrap();
    assert_eq!(doc.node(owner).unwrap().transform.translation().x, 224.0);
}

#[test]
fn the_next_shape_from_the_keyboard_comes_connected_and_goes_on_typing() {
    let mut u = board();
    let a = id(&u.app.run("board.shape", json!({"shape": "diamond", "x": 0, "y": 0, "width": 200, "height": 120})).unwrap());
    // Shift+Cmd/Ctrl+Enter on a shape: the next shape, joined to it (#1597).
    crate::menus::invoke(&mut u.app, "board.nextSticky");
    let doc = u.app.session.doc().unwrap();
    let te = u.app.session.ds().unwrap().text_edit.clone().expect("typing in the new shape");
    let b = figcraft_engine::board::owner_of_text(doc, te.id).unwrap();
    assert!(matches!(doc.node(b).unwrap().board, Some(BoardItem::Shape { shape: BoardShape::Diamond })));
    let joined = doc.nodes().any(|n| {
        matches!(&n.board, Some(BoardItem::Connector(k)) if k.from == figcraft_doc::End::Node { node: a, side: figcraft_doc::Side::Right, at: None }
            && k.to == figcraft_doc::End::Node { node: b, side: figcraft_doc::Side::Left, at: None })
    });
    assert!(joined, "a connector from the first shape's right side to the new one's left");
}

#[test]
fn a_board_page_has_a_dot_grid_under_its_layers_thinned_out_zoomed_out() {
    let mut u = board();
    let sticky = id(&u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap());
    u.app.session.execute("view.zoom100", &json!({})).unwrap();
    u.frame(vec![]);
    let t = crate::theme::Tokens::get(&u.ctx);
    let page = figcraft_doc::BOARD_PAGE;
    let bg = egui::Color32::from_rgb((page.r * 255.0).round() as u8, (page.g * 255.0).round() as u8, (page.b * 255.0).round() as u8);
    let dots = crate::board_bar::dots(&u.app, bg, &t).expect("a board has dots");
    assert!(dots.color.a > 0.0 && dots.color.r < 0.5, "dark dots on the light page: {:?}", dots.color);
    // The canvas render draws them on the page, and the layers over them.
    let ds = u.app.session.ds().unwrap();
    let view = figcraft_render::View { origin: (-60.0, -60.0), scale: 1.0, width: 400, height: 400 };
    let opts = figcraft_render::Options { dots: Some(dots), ..Default::default() };
    let pix = figcraft_render::render_view(&ds.doc, ds.page, &view, &opts).unwrap();
    let at = |x: f64, y: f64| {
        let p = pix.pixel((x + 60.0) as u32, (y + 60.0) as u32).unwrap();
        [p.red(), p.green(), p.blue()]
    };
    let plain = [bg.r(), bg.g(), bg.b()];
    let step = dots.step;
    assert_ne!(at(-2.0 * step, -2.0 * step), plain, "a dot on the page");
    assert_eq!(at(-2.0 * step + step / 2.0, -2.0 * step), plain, "between the dots");
    let fill = u.app.session.doc().unwrap().node(sticky).unwrap().fills[0].solid_color().unwrap().to_rgba8();
    assert_eq!(at(2.0 * step, 2.0 * step), [fill[0], fill[1], fill[2]], "the sticky covers the dot under it");
    // Zoomed out, the dots space out: every second, fourth… stays, the next to go fading.
    let dot_spacing = |z: f64| crate::board_bar::grid_spacing(z, 24.0, 2, 14.0);
    assert_eq!(dot_spacing(1.0), Some((24.0, ((24.0 - 14.0) / 14.0) as f32)));
    assert_eq!(dot_spacing(0.25).map(|d| d.0), Some(96.0));
    assert_eq!(dot_spacing(4.0), Some((24.0, 1.0)));
    for z in [1e-300, 1e-9, 0.01, 0.37, 1.0, 64.0, 1e300] {
        let (step, fade) = dot_spacing(z).unwrap();
        assert!(step * z >= 14.0 && step * z < 28.0 || step == 24.0, "{z}: {step}");
        assert!((0.0..=1.0).contains(&fade));
    }
    assert_eq!(dot_spacing(0.0), None);
    assert_eq!(dot_spacing(f64::NAN), None);
    // Design files have none.
    let d = Ui::new(Session::new());
    assert!(crate::board_bar::dots(&d.app, bg, &t).is_none());
}

#[test]
fn a_selected_connector_shows_its_ends_as_handles() {
    let mut u = board();
    let a = u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap()["id"].clone();
    let b = u.app.session.execute("board.sticky", &json!({"x": 400, "y": 0})).unwrap()["id"].clone();
    u.app.session.execute("board.connector", &json!({"from": a, "to": b, "style": "straight"})).unwrap();
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let ends = [u.app.to_screen(204.0, 100.0), u.app.to_screen(396.0, 100.0)];
    for end in ends {
        let ring = shapes.iter().any(|s| matches!(s, egui::Shape::Circle(c) if (c.center - end).length() < 0.5 && c.radius == 5.0));
        assert!(ring, "a handle at {end:?}");
    }
}

fn drag_board_ink(u: &mut Ui) -> (Pos2, Pos2, egui::FullOutput) {
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let start = u.app.to_screen(10.0 / zoom, 20.0 / zoom);
    u.button(start, true);
    for i in 1..=5 {
        let point = u.app.to_screen((10.0 + 14.0 * f64::from(i)) / zoom, (20.0 + 8.0 * f64::from(i % 2)) / zoom);
        u.frame(vec![Event::PointerMoved(point)]);
    }
    let end = u.app.to_screen(94.0 / zoom, 20.0 / zoom);
    let frame = u.frame_output(vec![Event::PointerMoved(end)]);
    (start, end, frame)
}

#[test]
fn board_marker_preview_keeps_the_stroke_width_when_zoomed_out() {
    let mut u = board();
    u.app.session.ds_mut().unwrap().view.zoom = 0.1;
    u.app.run("tool.marker", json!({"color": "#3067A9"}));
    u.frame(vec![]);
    let (start, end, frame) = drag_board_ink(&mut u);
    let preview = flat(&frame.shapes)
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Path(path)
                if !path.closed
                    && path.points.len() >= 3
                    && path.points.first().is_some_and(|p| p.distance(start) < 0.5)
                    && path.points.last().is_some_and(|p| p.distance(end) < 0.5) =>
            {
                Some(path.stroke)
            }
            _ => None,
        })
        .expect("the stroke preview connects the sampled points");
    u.button(end, false);
    let ds = u.app.session.ds().unwrap();
    let ink = ds.doc.nodes().find(|node| node.board == Some(BoardItem::Ink)).expect("a completed ink stroke");
    let width = (ink.stroke.weight * ds.view.zoom) as f32;
    assert!((preview.width - width).abs() < 0.01, "preview width {} at this zoom, committed width {width}", preview.width);
    let expected = crate::theme::doc_c32(&u.ctx, ink.strokes[0].solid_color().unwrap());
    assert_eq!(preview.color, egui::epaint::ColorMode::Solid(expected));
}

#[test]
fn board_highlighter_preview_multiplies_with_the_same_backdrop_as_the_committed_stroke() {
    for background in ["#72C694", "#000000"] {
        let mut u = board();
        u.app.session.ds_mut().unwrap().view.zoom = 1.0;
        u.app.run("page.setBackground", json!({"color": background}));
        u.app.run("tool.highlighter", json!({"color": "#3067A9"}));
        u.frame(vec![]);
        let scale = f64::from(u.ctx.pixels_per_point()) * u.app.session.ds().unwrap().view.zoom;
        let view = figcraft_render::View { origin: (0.0, 0.0), scale, width: 128, height: 64 };
        let opts = figcraft_render::Options { background: figcraft_color::Color::from_hex(background), ..Default::default() };
        let render = |u: &Ui| {
            let ds = u.app.session.ds().unwrap();
            figcraft_render::render_view(&u.app.canvas_document(ds).0, ds.page, &view, &opts).unwrap().data().to_vec()
        };
        let original = render(&u);
        let undo = u.app.session.undo_labels(10);
        let (_, end, _) = drag_board_ink(&mut u);
        let preview = render(&u);
        assert!(!u.app.session.doc().unwrap().nodes().any(|node| node.board == Some(BoardItem::Ink)));
        assert_eq!(u.app.session.undo_labels(10), undo, "preview does not add undo entries");
        u.button(end, false);
        let committed = render(&u);
        assert!(preview == committed, "preview and final ink should blend identically over {background}");
        assert_eq!(committed == original, background == "#000000", "Multiply should preserve black and darken colour");
        let (_, end, _) = drag_board_ink(&mut u);
        u.app.session.escape().unwrap();
        u.button(end, false);
        assert!(render(&u) == committed, "Escape discards the second preview");
    }
}

#[test]
fn the_board_grid_follows_its_settings() {
    let mut u = board();
    u.app.session.execute("view.zoom100", &json!({})).unwrap();
    u.frame(vec![]);
    let t = crate::theme::Tokens::get(&u.ctx);
    let bg = egui::Color32::from_rgb(240, 240, 240);
    let usual = crate::board_bar::dots(&u.app, bg, &t).unwrap();
    assert!(!usual.lines && usual.major == 2);
    // Lines, as fine at any zoom.
    u.app.run("board.grid", json!({"style": "lines"}));
    let lines = crate::board_bar::dots(&u.app, bg, &t).unwrap();
    assert!(lines.lines && lines.major == 2 && lines.color.a < usual.color.a, "lines start fainter than dots");
    // Graph paper: a strong line every 5 cells of 8, the cells in between fainter even zoomed in.
    u.app.run("board.grid", json!({"style": "graph", "spacing": 8, "major": 5}));
    u.app.session.ds_mut().unwrap().view.zoom = 4.0;
    let graph = crate::board_bar::dots(&u.app, bg, &t).unwrap();
    assert_eq!((graph.lines, graph.major, graph.step), (true, 5, 8.0));
    assert!(graph.faded.a < graph.color.a);
    // Zoomed out, the fine cells go and the strong lines stay: the step grows by fives.
    u.app.session.ds_mut().unwrap().view.zoom = 0.25;
    let far = crate::board_bar::dots(&u.app, bg, &t).unwrap();
    assert_eq!(far.step, 8.0 * 5.0, "40 × 0.25 = 10 points apart, the closest lines come");
    assert_eq!(far.faded.a, 0.0, "the cells the next step drops have faded out");
    // More contrast: stronger marks; larger: larger.
    u.app.run("board.grid", json!({"style": "dots", "contrast": 3, "size": 2}));
    let strong = crate::board_bar::dots(&u.app, bg, &t).unwrap();
    assert!(strong.color.a > usual.color.a * 2.5 && strong.size > usual.size * 0.25 * 1.5, "{strong:?}");
    // None: no grid.
    u.app.run("board.grid", json!({"style": "none"}));
    assert!(crate::board_bar::dots(&u.app, bg, &t).is_none());
    use crate::board_bar::grid_spacing;
    assert_eq!(grid_spacing(1.0, 24.0, 5, 0.0), None);
    assert_eq!(grid_spacing(1e-320, 512.0, 2, 14.0), None, "no finite step that far out");
    assert!(grid_spacing(1e-300, 4.0, 12, 10.0).is_some_and(|(step, _)| step.is_finite()));
}

#[test]
fn preferences_set_the_board_grid_and_the_default_dots_keep_their_size() {
    let mut u = board();
    let bg = egui::Color32::from_rgb(240, 240, 240);
    // The default grid: dots a point and a half across at 100 %, one to three points on screen.
    for (zoom, on_screen) in [(1.0, 1.5), (0.25, 1.0), (4.0, 3.0)] {
        u.app.session.ds_mut().unwrap().view.zoom = zoom;
        let t = crate::theme::Tokens::get(&u.ctx);
        let size = crate::board_bar::dots(&u.app, bg, &t).unwrap().size;
        assert!((size * zoom - on_screen).abs() < 1e-9, "at {zoom}: {size}");
    }
    u.app.session.ds_mut().unwrap().view.zoom = 1.0;
    u.app.ui.preferences = true;
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Board grid") && has_text(&shapes, "Spacing"));
    assert!(!has_text(&shapes, "Strong line every") && !has_text(&shapes, "Reset grid"), "dots, as usual");
    click(&mut u, text_center(&shapes, "Graph paper"));
    assert_eq!(u.app.session.prefs.board_grid.style, figcraft_engine::board_grid::GridStyle::Graph);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Strong line every"), "graph paper's cells per strong line");
    click(&mut u, text_center(&shapes, "Reset grid"));
    assert_eq!(u.app.session.prefs.board_grid, Default::default());
    // No grid: nothing to set but the style.
    u.app.run("board.grid", json!({"style": "none"}));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Board grid") && !has_text(&shapes, "Spacing"));
}

/// The bar over a table: its colours go on the cell clicked in it, or on every cell.
#[test]
fn the_bars_colours_go_on_the_picked_cell_or_the_whole_table() {
    let mut u = board();
    let t = id(&u.app.run("board.table", json!({"rows": 2, "columns": 2, "x": 0, "y": 0})).unwrap());
    u.frame(vec![]);
    u.frame(vec![]);
    let cell_of = |u: &Ui, r: usize, c: usize| {
        let d = u.app.session.doc().unwrap();
        let row = d.node(t).unwrap().children[r];
        d.node(row).unwrap().children[c]
    };
    let filled = |u: &Ui, n: NodeId| !u.app.session.doc().unwrap().node(n).unwrap().fills.is_empty();
    let swatch = |u: &mut Ui| {
        let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        let b = tree.iter().map(|(_, n)| n).find(|n| n.label() == Some("Blue")).and_then(|n| n.bounds()).unwrap();
        pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let (a, b) = (cell_of(&u, 1, 1), cell_of(&u, 1, 0));
    let at = u.app.to_screen(240.0, 60.0);
    click(&mut u, at);
    assert_eq!(figcraft_engine::board_table::active_cell(&u.app.session), Some(a));
    let blue = swatch(&mut u);
    click(&mut u, blue);
    assert!(filled(&u, a) && !filled(&u, b), "only the picked cell");
    // Off the table and back: the table again, not the cell.
    let off = u.app.to_screen(900.0, 700.0);
    click(&mut u, off);
    click(&mut u, at);
    assert_eq!(u.app.session.selection(), [t]);
    assert_eq!(figcraft_engine::board_table::active_cell(&u.app.session), None);
    let blue = swatch(&mut u);
    click(&mut u, blue);
    assert!(filled(&u, b), "the whole table");
}

/// A 2 × 3 table at the page's origin, selected, its cells `A1`…`C2`; the accessibility tree on.
fn grab_table(u: &mut Ui) -> NodeId {
    let cells = json!([["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
    let t = id(&u.app.run("board.table", json!({"cells": cells, "x": 0, "y": 0})).unwrap());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame(vec![]);
    t
}

/// The cells' texts, row by row.
fn table_texts(u: &Ui, t: NodeId) -> Vec<Vec<String>> {
    let d = u.app.session.doc().unwrap();
    let rows = d.node(t).unwrap().children.iter().copied().filter(|c| !d.node(*c).unwrap().child_layout.absolute);
    let text = |cell: &NodeId| match &d.node(d.node(*cell).unwrap().children[0]).unwrap().kind {
        figcraft_doc::NodeKind::Text(td) => td.characters.clone(),
        _ => panic!("not text"),
    };
    rows.map(|r| d.node(r).unwrap().children.iter().map(text).collect()).collect()
}

/// The middle of row `r`'s grabber (14 px left of the table) or column `c`'s (14 px above it).
fn row_grab(u: &Ui, t: NodeId, r: usize) -> Pos2 {
    let d = u.app.session.doc().unwrap();
    let rows: Vec<f64> =
        d.node(t).unwrap().children.iter().filter_map(|c| d.node(*c)).filter(|n| !n.child_layout.absolute).map(|n| n.height).collect();
    let y = rows[..r].iter().sum::<f64>() + rows[r] / 2.0;
    u.app.to_screen(0.0, y) - egui::vec2(14.0, 0.0)
}

fn column_grab(u: &Ui, c: usize) -> Pos2 {
    u.app.to_screen(160.0 * c as f64 + 80.0, 0.0) - egui::vec2(0.0, 14.0)
}

/// The middle of the control the accessibility tree labels `label`, if it is on screen.
fn labelled(u: &mut Ui, label: &str) -> Option<Pos2> {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let b = tree.iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).and_then(|n| n.bounds())?;
    Some(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
}

fn mouse_drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.frame(vec![Event::PointerMoved(from)]);
    let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![press(from, true)]);
    for t in 1..=8 {
        u.frame(vec![Event::PointerMoved(from + (to - from) * (t as f32 / 8.0))]);
    }
    u.frame(vec![press(to, false)]);
    u.frame(vec![]);
}

/// A click on a row's grabber picks the whole row: the bar's colours go on its cells, and the bar
/// offers inserting a row above or below it and deleting it.
#[test]
fn a_grabber_click_picks_the_row_and_the_bar_edits_it() {
    let mut u = board();
    let t = grab_table(&mut u);
    assert!(labelled(&mut u, "Add row").is_some() && labelled(&mut u, "Insert row above").is_none());
    let at = row_grab(&u, t, 1);
    click(&mut u, at);
    assert_eq!(u.app.session.selection(), [t]);
    let line = figcraft_engine::board_table::picked_line(&u.app.session).unwrap();
    assert_eq!((line.column, line.index), (false, 1));
    let picked = figcraft_engine::board_table::active_cells(&u.app.session);
    assert_eq!(picked.len(), 3);
    let blue = labelled(&mut u, "Blue").unwrap();
    click(&mut u, blue);
    let d = u.app.session.doc().unwrap();
    assert!(picked.iter().all(|c| !d.node(*c).unwrap().fills.is_empty()), "every cell of the row");
    let first_row = d.node(t).unwrap().children[0];
    assert!(d.node(first_row).unwrap().children.iter().all(|c| d.node(*c).unwrap().fills.is_empty()), "no other row");
    // The row's menu on the bar: insert above it, then delete it.
    assert!(labelled(&mut u, "Add row").is_none());
    let above = labelled(&mut u, "Insert row above").unwrap();
    click(&mut u, above);
    assert_eq!(table_texts(&u, t), [vec!["A1", "B1", "C1"], vec!["", "", ""], vec!["A2", "B2", "C2"]]);
    let line = figcraft_engine::board_table::picked_line(&u.app.session).unwrap();
    assert_eq!(line.index, 2, "still the same row");
    let delete = labelled(&mut u, "Delete row").unwrap();
    click(&mut u, delete);
    assert_eq!(table_texts(&u, t), [vec!["A1", "B1", "C1"], vec!["", "", ""]]);
    assert!(figcraft_engine::board_table::picked_line(&u.app.session).is_none());
    // A column's grabber: its own menu.
    let at = column_grab(&u, 0);
    click(&mut u, at);
    let right = labelled(&mut u, "Insert column right").unwrap();
    click(&mut u, right);
    assert_eq!(table_texts(&u, t), [vec!["A1", "", "B1", "C1"], vec!["", "", "", ""]]);
}

/// The bar over a selected table stays above its column grabbers, so a press on one reaches it.
#[test]
fn the_bar_leaves_the_column_grabbers_clear() {
    let mut u = board();
    let t = grab_table(&mut u);
    // The bar is 40 tall, its swatches on its middle.
    let bar_bottom = labelled(&mut u, "Blue").unwrap().y + 20.0;
    let top = u.app.to_screen(0.0, 0.0).y;
    let reach = figcraft_engine::board_table::GRAB_REACH_PX as f32;
    assert!(bar_bottom <= top - reach, "bar to {bar_bottom}, grabbers from {}", top - reach);
    for c in 0..3 {
        let at = column_grab(&u, c);
        assert!(at.y > bar_bottom, "column {c}'s grabber at {at:?}");
        click(&mut u, at);
        let line = figcraft_engine::board_table::picked_line(&u.app.session).unwrap();
        assert_eq!((line.column, line.index), (true, c));
    }
    assert_eq!(u.app.session.selection(), [t]);
}

/// Dragging a grabber moves its row or column, in one undo step.
#[test]
fn dragging_a_grabber_moves_the_row_or_column() {
    let mut u = board();
    let t = grab_table(&mut u);
    let (from, to) = (column_grab(&u, 0), column_grab(&u, 2));
    mouse_drag(&mut u, from, to);
    assert_eq!(table_texts(&u, t), [["B1", "C1", "A1"], ["B2", "C2", "A2"]]);
    // The moved column stays picked, and the table stays where it was.
    let line = figcraft_engine::board_table::picked_line(&u.app.session).unwrap();
    assert_eq!((line.column, line.index), (true, 2));
    let at = u.app.session.doc().unwrap().node(t).unwrap().transform.translation();
    assert_eq!((at.x, at.y), (0.0, 0.0));
    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(table_texts(&u, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]], "one undo step");
    // A row's grabber dragged below the table: the last row.
    let from = row_grab(&u, t, 0);
    let to = u.app.to_screen(0.0, 400.0) - egui::vec2(14.0, 0.0);
    mouse_drag(&mut u, from, to);
    assert_eq!(table_texts(&u, t), [["A2", "B2", "C2"], ["A1", "B1", "C1"]]);
}

/// Moving a selected connector's end with the mouse: it snaps to a side, and with Cmd/Ctrl held it
/// goes where the pointer is on the object.
#[test]
fn cmd_while_moving_a_connector_end_places_it_on_the_object() {
    let mut u = board();
    let a = id(&u.app.run("board.shape", json!({"shape": "rectangle", "x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    let b = id(&u.app.run("board.shape", json!({"shape": "rectangle", "x": 400, "y": 0, "width": 200, "height": 100})).unwrap());
    let k = id(&u.app.run("board.connector", json!({"from": a, "to": b, "style": "straight"})).unwrap());
    u.app.run("select.set", json!({"ids": [k]}));
    u.frame(vec![]);
    u.frame(vec![]);
    let end = |u: &Ui| match &u.app.session.doc().unwrap().node(k).unwrap().board {
        Some(BoardItem::Connector(c)) => c.to,
        other => panic!("{other:?}"),
    };
    let drag = |u: &mut Ui, mods: Modifiers| {
        let from = u.app.to_screen(400.0, 50.0);
        let to = u.app.to_screen(550.0, 25.0);
        u.frame_with(vec![Event::PointerMoved(from)], mods);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: mods };
        u.frame_with(vec![press(from, true)], mods);
        for t in 1..=8 {
            u.frame_with(vec![Event::PointerMoved(from + (to - from) * (t as f32 / 8.0))], mods);
        }
        u.frame_with(vec![press(to, false)], mods);
        u.frame_with(vec![], mods);
    };
    drag(&mut u, Modifiers::COMMAND);
    assert_eq!(end(&u), figcraft_doc::End::Node { node: b, side: figcraft_doc::Side::Auto, at: Some([0.75, 0.25]) });
    u.app.run("edit.undo", json!({}));
    u.app.run("select.set", json!({"ids": [k]}));
    u.frame(vec![]);
    drag(&mut u, Modifiers::NONE);
    assert!(matches!(end(&u), figcraft_doc::End::Node { at: None, side: figcraft_doc::Side::Right, .. }), "{:?}", end(&u));
}

/// `board.mindMap` at the page's origin: the first node, its three children and their branches.
pub(crate) fn mind_map(u: &mut Ui) -> (NodeId, [NodeId; 3], [NodeId; 3]) {
    let out = u.app.run("board.mindMap", json!({"x": 0, "y": 0})).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    let kids = out["children"].as_array().unwrap();
    let pick = |key: &str| -> [NodeId; 3] { [0, 1, 2].map(|i| NodeId(kids[i][key].as_u64().unwrap())) };
    (id(&out), pick("id"), pick("connector"))
}

/// The node whose text is being typed in.
fn typing_in(u: &Ui) -> Option<NodeId> {
    let te = u.app.session.ds().ok()?.text_edit.clone()?;
    figcraft_engine::board::owner_of_text(u.app.session.doc().ok()?, te.id)
}

/// The layer a mind map branch arrives at `n` from.
fn parent(u: &Ui, n: NodeId) -> Option<NodeId> {
    u.app.session.doc().unwrap().nodes().find_map(|l| match &l.board {
        Some(BoardItem::Connector(c)) if c.branch && c.to.node() == Some(n) => c.from.node(),
        _ => None,
    })
}

fn mind_nodes(u: &Ui) -> usize {
    u.app.session.doc().unwrap().nodes().filter(|n| n.board == Some(BoardItem::MindNode)).count()
}

fn middle(u: &Ui, n: NodeId) -> f64 {
    u.app.session.doc().unwrap().world_bounds(n).unwrap().center().y
}

fn text_of_node(u: &Ui, n: NodeId) -> String {
    let t = figcraft_engine::board::text_of(u.app.session.doc().unwrap(), n).unwrap();
    u.app.session.doc().unwrap().node(t).unwrap().kind.text().unwrap().characters.clone()
}

pub(crate) fn select(u: &mut Ui, ids: &[NodeId]) {
    u.app.session.execute("select.set", &json!({"ids": ids})).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
}

#[test]
fn the_shapes_flyout_ends_in_a_mind_map_that_a_click_places_and_types_in() {
    let mut u = board();
    let cells = BoardShape::ALL.len() + 1;
    pick_option(&mut u, 3, cells - 1, cells);
    assert_eq!(u.app.session.tool.tool, ToolId::MindMap);
    assert!(u.app.ui.tool_flyout.is_none(), "the flyout closed");
    let at = u.app.canvas.rect.center();
    let p = u.app.to_page(at);
    click(&mut u, at);
    assert_eq!(mind_nodes(&u), 4);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if c.branch)).count(), 3);
    let root = typing_in(&u).expect("typing in the first node");
    assert_eq!(parent(&u, root), None);
    let b = doc.world_bounds(root).unwrap();
    assert!((b.x0 - p.x).abs() < 0.01 && (b.center().y - p.y).abs() < 0.01, "{b:?} at {p:?}");
    let te = u.app.session.ds().unwrap().text_edit.clone().unwrap();
    assert_eq!((te.anchor.min(te.caret), te.anchor.max(te.caret)), (0, 5));
    assert_eq!(u.app.session.tool.tool, ToolId::Move);
    u.frame(vec![Event::Text("Plan".into())]);
    assert_eq!(text_of_node(&u, root), "Plan");
    let x1 = u.app.session.doc().unwrap().world_bounds(root).unwrap().x1;
    for n in u.app.session.doc().unwrap().nodes().filter(|n| n.board == Some(BoardItem::MindNode) && n.id != root) {
        let k = u.app.session.doc().unwrap().world_bounds(n.id).unwrap();
        assert!((k.x0 - (x1 + 88.0)).abs() < 1e-6, "the map followed the typing");
    }
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(typing_in(&u), None);
    assert_eq!(u.app.session.selection(), vec![root]);
}

#[test]
fn cmd_enter_adds_a_child_shift_cmd_enter_a_sibling_and_typing_goes_on() {
    let mut u = board();
    let (root, [_, c1, _], _) = mind_map(&mut u);
    select(&mut u, &[c1]);
    press(&mut u, Key::Enter, Modifiers::COMMAND);
    let g = typing_in(&u).expect("typing in the new child");
    assert!(![c1, root].contains(&g));
    assert_eq!(parent(&u, g), Some(c1));
    u.frame(vec![Event::Text("deep".into())]);
    press(&mut u, Key::Enter, Modifiers::COMMAND);
    let gg = typing_in(&u).expect("typing in the grandchild");
    assert_eq!(parent(&u, gg), Some(g));
    assert_eq!(text_of_node(&u, g), "deep");
    press(&mut u, Key::Enter, Modifiers::SHIFT | Modifiers::COMMAND);
    let h = typing_in(&u).expect("typing in the sibling");
    assert_eq!(parent(&u, h), Some(g));
    assert!(middle(&u, h) > middle(&u, gg));
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(u.app.session.selection(), vec![h]);
    press(&mut u, Key::Enter, Modifiers::SHIFT | Modifiers::COMMAND);
    let i = typing_in(&u).expect("typing in the next sibling");
    assert_eq!(parent(&u, i), Some(g));
    assert!(middle(&u, i) > middle(&u, h));
    // The first node has no sibling.
    press(&mut u, Key::Escape, Modifiers::NONE);
    let count = mind_nodes(&u);
    select(&mut u, &[root]);
    press(&mut u, Key::Enter, Modifiers::SHIFT | Modifiers::COMMAND);
    assert_eq!(mind_nodes(&u), count);
    assert!(u.app.ui.last_error.as_deref().is_some_and(|e| e.contains("first node")), "{:?}", u.app.ui.last_error);
    // A sticky keeps its key.
    let st = id(&u.app.run("board.sticky", json!({"x": 900, "y": 0})).unwrap());
    select(&mut u, &[st]);
    press(&mut u, Key::Enter, Modifiers::SHIFT | Modifiers::COMMAND);
    let n = typing_in(&u).expect("typing in the new sticky");
    assert_eq!(u.app.session.doc().unwrap().node(n).unwrap().transform.translation().x, 1124.0);
}

#[test]
fn tab_selects_the_next_sibling_and_enter_types_in_it() {
    let mut u = board();
    let (_, [c0, c1, c2], _) = mind_map(&mut u);
    select(&mut u, &[c0]);
    for want in [c1, c2, c0] {
        press(&mut u, Key::Tab, Modifiers::NONE);
        assert_eq!(u.app.session.selection(), vec![want]);
    }
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    assert_eq!(u.app.session.selection(), vec![c2]);
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(typing_in(&u), Some(c2));
    let te = u.app.session.ds().unwrap().text_edit.clone().unwrap();
    assert_eq!((te.anchor.min(te.caret), te.anchor.max(te.caret)), (0, 6), "all of Idea 3");
    u.frame(vec![Event::Text("x".into())]);
    assert_eq!(text_of_node(&u, c2), "x");
}

#[test]
fn the_bar_colours_and_sizes_a_node_and_restyles_a_branch_without_line_types() {
    let mut u = board();
    let (_, [c0, c1, _], lines) = mind_map(&mut u);
    select(&mut u, &[c0]);
    let r = bar(&u).expect("the bar shows");
    assert_eq!(r.width(), 436.0, "colours, text sizes, then the layout menu");
    let text = figcraft_engine::board::text_of(u.app.session.doc().unwrap(), c0).unwrap();
    let ink = u.app.session.doc().unwrap().node(text).unwrap().fills.clone();
    click(&mut u, pos2(r.min.x + 8.0 + 5.0 * 24.0 + 10.0, r.center().y));
    assert_ne!(u.app.session.doc().unwrap().node(text).unwrap().fills, ink);
    let r = bar(&u).unwrap();
    click(&mut u, pos2(r.min.x + 208.0 + 2.0 * 30.0 + 14.0, r.center().y));
    assert_eq!(u.app.session.doc().unwrap().node(text).unwrap().kind.text().unwrap().style.font_size, 24.0);
    select(&mut u, &[lines[1]]);
    assert_eq!(bar(&u).unwrap().width(), 414.0);
    let child = u.app.session.doc().unwrap().world_bounds(c1).unwrap();
    crate::board_line_tests::pick(&mut u, 232.0 + 31.0, "Circle");
    let doc = u.app.session.doc().unwrap();
    let line = doc.node(lines[1]).unwrap();
    assert_eq!(line.stroke.cap_start, figcraft_doc::StrokeCap::CircleFilled);
    assert!(matches!(&line.board, Some(BoardItem::Connector(c)) if c.routing == Routing::Curved && c.branch));
    assert_eq!(doc.world_bounds(c1).unwrap(), child, "the child has not moved");
    // A branch with an ordinary connector keeps the line types.
    let a = id(&u.app.run("board.sticky", json!({"x": 900, "y": 0})).unwrap());
    let b = id(&u.app.run("board.sticky", json!({"x": 1300, "y": 0})).unwrap());
    let k = id(&u.app.run("board.connector", json!({"from": a, "to": b})).unwrap());
    select(&mut u, &[lines[1], k]);
    assert_eq!(bar(&u).unwrap().width(), 512.0);
}

#[test]
fn cmd_enter_is_the_mind_maps_only_on_a_mind_map_node() {
    let mut u = board();
    let st = id(&u.app.run("board.sticky", json!({"x": 900, "y": 0})).unwrap());
    select(&mut u, &[st]);
    let count = u.app.session.doc().unwrap().ids().count();
    press(&mut u, Key::Enter, Modifiers::COMMAND);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count);
    assert!(u.app.session.ds().unwrap().text_edit.is_none());
    assert_eq!(u.app.ui.last_error, None);
    // While typing in the sticky it ends the edit, as before.
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![Event::Text("x".into())]);
    assert_eq!(typing_in(&u), Some(st));
    press(&mut u, Key::Enter, Modifiers::COMMAND);
    assert!(u.app.session.ds().unwrap().text_edit.is_none(), "the edit ended");
    assert_eq!(text_of_node(&u, st), "x");
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count);
    assert_eq!(u.app.ui.last_error, None);
    // A design file.
    let mut d = Ui::new(Session::new());
    d.frame(vec![]);
    d.app.session.execute("text.create", &json!({"x": 0, "y": 0, "text": "hi"})).unwrap();
    d.frame(vec![]);
    press(&mut d, Key::Enter, Modifiers::NONE);
    assert!(d.app.session.ds().unwrap().text_edit.is_some());
    press(&mut d, Key::Enter, Modifiers::COMMAND);
    assert!(d.app.session.ds().unwrap().text_edit.is_none());
    assert_eq!(d.app.ui.last_error, None);
    // The control channel's key.
    let key = json!({"key": "Enter", "cmd": true});
    let ctx = u.ctx.clone();
    select(&mut u, &[st]);
    let count = u.app.session.doc().unwrap().ids().count();
    let r = crate::control::handle(&mut u.app, &ctx, "ui.key", &key);
    assert!(!format!("{r:?}").contains("board.mindMapAdd"), "{r:?}");
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count);
    assert_eq!(u.app.ui.last_error, None);
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(typing_in(&u), Some(st));
    let r = crate::control::handle(&mut u.app, &ctx, "ui.key", &key);
    assert!(!format!("{r:?}").contains("board.mindMapAdd"), "{r:?}");
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count);
    assert_eq!(u.app.ui.last_error, None);
    // On a mind map node it is the child.
    press(&mut u, Key::Escape, Modifiers::NONE);
    let (_, [c0, ..], _) = mind_map(&mut u);
    select(&mut u, &[c0]);
    let r = crate::control::handle(&mut u.app, &ctx, "ui.key", &key).unwrap();
    assert_eq!(r, json!({"command": "board.mindMapAdd"}));
    let g = typing_in(&u).expect("typing in the new child");
    assert_eq!(parent(&u, g), Some(c0));
}

#[test]
fn a_selected_sticky_has_a_size_menu_instead_of_the_size_cells() {
    let mut u = board();
    let r = u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "Alpha"})).unwrap();
    let note = figcraft_engine::board::text_of(u.app.session.doc().unwrap(), id(&r)).unwrap();
    u.frame(vec![]);
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Small"), "the menu reads Small");
    assert!(!has_text(&shapes, "XL"), "no S/M/L/XL cells");
    // The menu sits after the 8 colours (208 from the bar's left edge).
    let b = bar(&u).expect("the bar shows");
    click(&mut u, pos2(b.min.x + 208.0 + 40.0, b.center().y));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    // Each row is padded to line up with the check mark on the current one.
    for name in ["✓ Small", "    Medium", "    Large", "    Extra large", "    Huge"] {
        assert!(has_text(&shapes, name), "{name:?} in the menu");
    }
    click(&mut u, text_center(&shapes, "    Large"));
    let size = |u: &Ui| u.app.session.doc().unwrap().node(note).unwrap().kind.text().unwrap().style.font_size;
    assert_eq!(size(&u), 40.0);
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Large") && !has_text(&shapes, "Small"), "the menu reads Large");
}

fn code_language(u: &Ui, block: NodeId) -> Option<figcraft_doc::CodeLanguage> {
    match u.app.session.doc().unwrap().node(block)?.board {
        Some(BoardItem::CodeBlock { language }) => Some(language),
        _ => None,
    }
}

#[test]
fn the_text_flyout_and_the_backtick_key_choose_the_code_block_tool_a_click_places_and_types_in() {
    let mut u = board();
    let caret = pos2(group_x(&u, 5) + 42.0, pill(&u).center().y);
    click(&mut u, caret);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "Code block"));
    assert_eq!(u.app.session.tool.tool, ToolId::CodeBlock);
    assert!(u.app.ui.tool_flyout.is_none(), "the flyout closed");
    u.app.run("tool.set", json!({"tool": "move"}));
    press(&mut u, Key::Backtick, Modifiers::NONE);
    assert_eq!(u.app.session.tool.tool, ToolId::CodeBlock);
    let at = u.app.canvas.rect.center();
    let p = u.app.to_page(at);
    click(&mut u, at);
    let block = typing_in(&u).expect("typing in the new block");
    let b = u.app.session.doc().unwrap().world_bounds(block).unwrap();
    assert!((b.center().x - p.x).abs() < 0.01 && (b.center().y - p.y).abs() < 0.01, "{b:?} round {p:?}");
    assert_eq!(code_language(&u, block), Some(figcraft_doc::CodeLanguage::Typescript));
    u.frame(vec![Event::Text("let a = 1;".into())]);
    assert_eq!(text_of_node(&u, block), "let a = 1;");
    assert_eq!(u.app.session.tool.tool, ToolId::Move);
}

#[test]
fn a_selected_code_block_has_a_language_menu() {
    let mut u = board();
    let block = id(&u.app.session.execute("board.codeBlock", &json!({"x": 0, "y": 0, "text": "x = 1"})).unwrap());
    select(&mut u, &[block]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "TypeScript"), "the menu reads TypeScript");
    let b = bar(&u).expect("the bar shows");
    click(&mut u, pos2(b.min.x + 8.0 + 50.0, b.center().y));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    for name in ["✓ TypeScript", "    Bash", "    Plain text", "    Python"] {
        assert!(has_text(&shapes, name), "{name:?} in the menu");
    }
    click(&mut u, text_center(&shapes, "    Python"));
    assert_eq!(code_language(&u, block), Some(figcraft_doc::CodeLanguage::Python));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Python") && !has_text(&shapes, "TypeScript"), "the menu reads Python");
    // Undo puts the language back.
    u.app.run("edit.undo", json!({}));
    assert_eq!(code_language(&u, block), Some(figcraft_doc::CodeLanguage::Typescript));
}
