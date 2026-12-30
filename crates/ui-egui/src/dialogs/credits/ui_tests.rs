//! The credits tabs as drawn, through egui headless with FigCraft's fonts and theme: every column
//! keeps its measured width and scrolls when needed, switching the Contributors view keeps its size, clicking a header sorts
//! by it, and empty tables (no contributors.json) draw a note instead.

use egui::{Event, Pos2, RawInput, Rect, vec2};

use super::*;
use crate::dialogs::ABOUT_WIDTH;

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// `n` contributors with distinct, realistic-sized counts (six-digit line counts, a long login).
fn people(n: u64) -> Vec<Contributor> {
    (0..n)
        .map(|i| Contributor {
            login: if i == 0 { "nullpointerexception" } else { leak(format!("user{i:02}")) },
            display_name: None,
            real_name: None,
            prs: 100 + i,
            commits: 1000 + i,
            lines_added: 277_000 + i,
            lines_deleted: 22_000 + i,
            binary_added: 30 + i,
            binary_deleted: i,
            first_commit: leak(format!("2026-09-{:02}T00:00:00Z", 1 + i % 28)),
            last_commit: "2026-10-07T00:00:00Z",
        })
        .collect()
}

fn model(name: &'static str, commits: u64) -> Model {
    Model { company: "Anthropic", model: name, version: "5.5", commits, lines_added: 150_000 + commits, lines_deleted: 20_000 }
}

/// A headless egui with FigCraft's fonts and light theme; `draw` runs inside a fixed-width column.
struct Ui {
    ctx: egui::Context,
    time: f64,
}

impl Ui {
    fn new() -> Self {
        let ctx = crate::framework::headless_context();
        crate::theme::install_fonts(&ctx, false, 0);
        crate::theme::apply(&ctx, Tokens::light());
        let mut u = Self { ctx, time: 0.0 };
        // Fonts set now take effect on the next frame.
        u.frame(vec![], |_| {});
        u
    }

    /// Store the About table's current view in test context data.
    fn set_view(&self, v: View) {
        self.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("credits_view"), v));
    }

    /// Read the stored About table view, defaulting when unset.
    fn view(&self) -> View {
        self.ctx.data(|d| d.get_temp::<View>(egui::Id::unique("credits_view"))).unwrap_or_default()
    }

    /// One frame; returns the rect `draw` filled.
    fn frame(&mut self, events: Vec<Event>, mut draw: impl FnMut(&mut egui::Ui)) -> Rect {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(ABOUT_WIDTH + 40.0, 600.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut drawn = Rect::NOTHING;
        self.ctx
            .run_ui(input, |ui| {
                ui.set_width(ABOUT_WIDTH);
                drawn = ui.scope(|ui| draw(ui)).response.rect;
            })
            .textures_delta
            .clear();
        drawn
    }

    fn click(&mut self, at: Pos2, draw: impl Fn(&mut egui::Ui)) {
        let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(at)], &draw);
        self.frame(vec![press(true)], &draw);
        self.frame(vec![press(false)], &draw);
        self.frame(vec![], &draw);
    }

    /// Run `f` with a `Ui` from a frame (for measuring text).
    fn measure<R>(&mut self, f: impl FnOnce(&egui::Ui) -> R) -> R {
        let mut f = Some(f);
        let mut out = None;
        self.frame(vec![], |ui| {
            if let Some(f) = f.take() {
                out = Some(f(ui));
            }
        });
        out.unwrap_or_else(|| panic!("no frame"))
    }
}

/// Keep measured columns and the name minimum, using horizontal scrolling when the font
/// needs more than the About window's width. No font is required to have Inter's metrics.
fn assert_table_columns_fit_or_scroll(u: &mut Ui, widths: &[Option<f32>]) {
    let mut columns = Vec::new();
    let mut minimum = 0.0;
    let mut scroll = 0.0;
    let mut drawn = Rect::NOTHING;
    for _ in 0..3 {
        columns.clear();
        drawn = u.frame(vec![], |ui| {
            scroll = ui.spacing().scroll.allocated_width();
            minimum = widths.iter().flatten().sum::<f32>() + scroll + NAME_MIN_W;
            credits_table(
                ui,
                "credits_width_test",
                widths,
                NAME_MIN_W,
                LIST_HEIGHT,
                |mut header| {
                    for i in 0..widths.len() {
                        header.col(|ui| {
                            columns.push((ui.max_rect(), ui.clip_rect()));
                            if i + 1 == widths.len() {
                                ui.scroll_to_rect_animation(ui.max_rect(), Some(egui::Align::Max), egui::style::ScrollAnimation::none());
                            }
                        });
                    }
                },
                |_| {},
            );
        });
    }
    assert!(drawn.width() <= ABOUT_WIDTH + 0.5, "table viewport grew to {} pt", drawn.width());
    assert_eq!(columns.len(), widths.len());
    for ((rect, _), width) in columns.iter().zip(widths) {
        if let Some(width) = width {
            assert!((rect.width() - width).abs() < 0.5, "measured column {width} became {} pt", rect.width());
        } else {
            assert!(rect.width() >= NAME_MIN_W - 0.5, "name column shrank to {} pt", rect.width());
        }
    }
    let content_width = columns.iter().map(|(rect, _)| rect.width()).sum::<f32>() + scroll;
    assert!((content_width - ABOUT_WIDTH.max(minimum)).abs() < 0.5, "content needs {minimum} pt, got {content_width}");
    let (last, clip) = columns.last().unwrap();
    assert!((last.intersect(*clip).width() - last.width()).abs() < 0.5, "last column cannot be scrolled fully into view: {last:?} in {clip:?}");
    if minimum <= ABOUT_WIDTH {
        let (first, clip) = columns.first().unwrap();
        assert!((first.intersect(*clip).width() - first.width()).abs() < 0.5, "a fitting table scrolled its first column out of view");
    }
}

#[test]
fn columns_keep_their_measured_widths_with_different_font_sizes() {
    for scale in [0.75, 1.0, 1.5] {
        let mut u = Ui::new();
        u.ctx.global_style_mut(|style| {
            style.text_styles.get_mut(&egui::TextStyle::Body).unwrap().size *= scale;
        });
        let list = people(8);
        let refs: Vec<&Contributor> = list.iter().collect();
        let widths = u.measure(|ui| contributor_widths(ui, &refs));
        assert_table_columns_fit_or_scroll(&mut u, &widths);
        let models: Vec<Model> = (0..8).map(|i| model(leak(format!("Claude Model {i}")), [228, 45, 6, 2, 2, 1, 1, 1][i])).collect();
        let rows: Vec<[String; 6]> = models.iter().map(|m| model_cells(m, 482)).collect();
        let widths = u.measure(|ui| model_widths(ui, &rows));
        assert_table_columns_fit_or_scroll(&mut u, &widths);
    }
}

#[test]
fn switching_the_contributors_view_keeps_its_size() {
    let list = people(60);
    let mut u = Ui::new();
    let mut height = |table| {
        u.set_view(View { table, ..View::default() });
        let mut r = Rect::NOTHING;
        for _ in 0..3 {
            r = u.frame(vec![], |ui| contributors_in(ui, &list, 1));
        }
        r.height()
    };
    let (bag, table) = (height(false), height(true));
    assert!((bag - table).abs() < 0.5, "{bag} pt tall as a grab bag, {table} pt as a table");
}

#[test]
fn clicking_a_header_sorts_by_it() {
    let list = people(12);
    let draw = |ui: &mut egui::Ui| contributors_in(ui, &list, 1);
    let mut u = Ui::new();
    u.set_view(View { table: true, ..View::default() });
    let mut r = Rect::NOTHING;
    for _ in 0..3 {
        r = u.frame(vec![], draw);
    }
    // The table fills the bottom LIST_HEIGHT of the tab; its header row is on top.
    let header_y = r.bottom() - LIST_HEIGHT + TABLE_HEADER_H / 2.0;
    let refs: Vec<&Contributor> = list.iter().collect();
    let widths = u.measure(|ui| contributor_widths(ui, &refs));
    let fixed: f32 = widths.iter().flatten().sum();
    let scroll = u.measure(|ui| ui.spacing().scroll.allocated_width());
    let name_w = (ABOUT_WIDTH - fixed - scroll).max(NAME_MIN_W);
    // The middle of column `i` (0 is the name).
    let x = |i: usize| r.left() + name_w + widths.iter().skip(1).take(i - 1).flatten().sum::<f32>() + widths[i].unwrap_or(0.0) / 2.0;
    assert_eq!((u.view().key, u.view().ascending), (SortKey::FirstCommit, true));
    let commits = SortKey::ALL.iter().position(|k| *k == SortKey::Commits).unwrap_or(0);
    u.click(Pos2::new(x(commits), header_y), draw);
    assert_eq!((u.view().key, u.view().ascending), (SortKey::Commits, false), "a count sorts biggest first");
    u.click(Pos2::new(x(commits), header_y), draw);
    assert_eq!((u.view().key, u.view().ascending), (SortKey::Commits, true), "clicking again reverses");
    let last = SortKey::ALL.len() - 1;
    u.click(Pos2::new(x(last), header_y), draw);
    assert_eq!((u.view().key, u.view().ascending), (SortKey::LastCommit, true), "a date sorts oldest first");
}

#[test]
fn empty_tables_draw_a_note() {
    // What a build without contributors.json shows: no table, no panic, on every view.
    let mut u = Ui::new();
    for table in [false, true] {
        u.set_view(View { table, ..View::default() });
        let r = u.frame(vec![], |ui| contributors_in(ui, &[], 0));
        assert!(r.height() > 0.0 && r.height() < LIST_HEIGHT, "{r:?}");
    }
    let r = u.frame(vec![], |ui| models_in(ui, &[], 0));
    assert!(r.height() > 0.0 && r.height() < 40.0, "{r:?}");
}

#[test]
fn the_models_table_is_as_tall_as_its_rows() {
    let mut u = Ui::new();
    let few = [model("Claude Opus", 80)];
    let many: Vec<Model> = (0..40).map(|i| model(leak(format!("Model {i}")), i)).collect();
    let mut h = |models: &[Model]| {
        let mut r = Rect::NOTHING;
        for _ in 0..2 {
            r = u.frame(vec![], |ui| models_in(ui, models, 81));
        }
        r.height()
    };
    let (one, lots) = (h(&few), h(&many));
    assert!(one < 3.0 * TABLE_ROW_H + TABLE_HEADER_H, "one model takes {one} pt");
    assert!(lots <= LIST_HEIGHT + 1.0, "40 models take {lots} pt");
}

#[test]
fn the_about_window_draws_every_tab() {
    // The whole app, with the compiled-in credits (whatever contributors.json held, or none).
    let ctx = crate::framework::headless_context();
    let mut app = crate::FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
    app.ui.about = true;
    for (i, tab) in crate::dialogs::AboutTab::ALL.into_iter().enumerate() {
        app.ui.about_tab = tab;
        for f in 0..3 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                time: Some((i * 3 + f) as f64 / 60.0),
                ..Default::default()
            };
            app.before_input(&ctx);
            ctx.run_ui(input, |ui| app.ui(ui)).textures_delta.clear();
        }
        assert!(app.ui.about, "{tab:?}: the About window closed");
        assert_eq!(app.ui.about_tab, tab);
    }
}

const WINDOW: f32 = 640.5;
const WIDTHS: [Option<f32>; 3] = [None, Some(80.0), Some(80.0)];
const NAME: f32 = 120.0;

/// One frame of a table long enough to scroll, in a window `width` wide; the rects of its header cells.
fn table_frame(ctx: &egui::Context, width: f32, widths: &[Option<f32>], name: f32, events: Vec<egui::Event>) -> Vec<Rect> {
    let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 300.0)));
    let raw = egui::RawInput { screen_rect, events, ..Default::default() };
    let mut cells = Vec::new();
    let out = ctx.run_ui(raw, |ui| {
        cells.clear();
        credits_table(
            ui,
            "test",
            widths,
            name,
            240.0,
            |mut header| {
                for _ in widths {
                    header.col(|ui| cells.push(ui.max_rect()));
                }
            },
            |body| {
                body.rows(TABLE_ROW_H, 40, |mut row| {
                    for _ in widths {
                        row.col(|ui| {
                            ui.label("x");
                        });
                    }
                });
            },
        );
    });
    out.drop_without_applying_deltas();
    cells
}

/// [`table_frame`] at the usual size.
fn settled_frame(ctx: &egui::Context) -> Vec<Rect> {
    table_frame(ctx, WINDOW, &WIDTHS, NAME, Vec::new())
}

/// A new context with the table open and settled, and the rects of its header cells.
fn opened_table() -> (egui::Context, Vec<Rect>) {
    let ctx = crate::framework::headless_context();
    settled_frame(&ctx);
    let cells = settled_frame(&ctx);
    (ctx, cells)
}

/// Drags a column's right edge (cells have no gap between them), then lets go.
fn drag_edge(ctx: &egui::Context, cell: Rect, by: f32) {
    let start = egui::pos2(cell.right(), cell.center().y);
    let halfway = start + vec2(by / 2.0, 0.0);
    let end = start + vec2(by, 0.0);
    let moved = egui::Event::PointerMoved;
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    for event in [moved(start), button(start, true), moved(halfway), moved(end), button(end, false)] {
        table_frame(ctx, WINDOW, &WIDTHS, NAME, vec![event]);
    }
}

#[test]
fn every_column_can_be_dragged_at_its_right_edge_and_stays_there() {
    let (_, opened) = opened_table();
    for (dragged, cell) in opened.iter().enumerate() {
        let (ctx, _) = opened_table();
        drag_edge(&ctx, *cell, -30.0);
        settled_frame(&ctx);
        let after = settled_frame(&ctx);
        for (column, (was, now)) in opened.iter().zip(&after).enumerate() {
            let want = if column == dragged { was.width() - 30.0 } else { was.width() };
            assert!((now.width() - want).abs() < 1.0, "dragging column {dragged}: column {column} is {now:?}, was {was:?}");
        }
    }
}

#[test]
fn a_changed_fit_replaces_the_column_widths() {
    let (ctx, opened) = opened_table();
    drag_edge(&ctx, opened[0], -30.0);
    let longer_name = table_frame(&ctx, WINDOW, &WIDTHS, NAME + 80.0, Vec::new());
    assert!((longer_name[0].width() - opened[0].width()).abs() < 1.0, "a longer name drops a dragged width: {longer_name:?}");
    let wider = table_frame(&ctx, WINDOW, &[None, Some(200.0), Some(80.0)], NAME, Vec::new());
    let widths: Vec<f32> = wider.iter().map(|c| c.width().round()).collect();
    assert!(widths.ends_with(&[200.0, 80.0]), "a longer cell widens its column: {widths:?}");
    // The table fills the window, which the layout rounds to whole points.
    assert!(wider[2].right() <= WINDOW.ceil(), "the table still fits the window: {wider:?}");
    let narrower = table_frame(&ctx, 400.0, &WIDTHS, NAME, Vec::new());
    assert!(narrower[2].right() <= 400.0, "a narrower window refits the table: {narrower:?}");
}

#[test]
fn scrolling_sideways_keeps_dragged_widths() {
    let (ctx, opened) = opened_table();
    drag_edge(&ctx, opened[0], 100.0);
    settled_frame(&ctx);
    let dragged = settled_frame(&ctx);
    assert!((dragged[0].width() - opened[0].width() - 100.0).abs() < 1.0, "the drag took: {dragged:?}");
    table_frame(&ctx, WINDOW, &WIDTHS, NAME, vec![egui::Event::PointerMoved(dragged[0].center())]);
    let mut scrolled = false;
    for delta in [-13.3, -27.77, -41.1, 30.6] {
        let wheel = egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(delta, 0.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
        };
        table_frame(&ctx, WINDOW, &WIDTHS, NAME, vec![wheel]);
        for _ in 0..8 {
            let cells = settled_frame(&ctx);
            assert!((cells[0].width() - dragged[0].width()).abs() < 1.0, "scrolled by {delta}: {cells:?}");
            scrolled |= cells[0].left() < dragged[0].left() - 1.0;
        }
    }
    assert!(scrolled, "the wheel never moved the table sideways");
}

#[test]
fn grab_bag_keeps_all_contributor_links_tab_reachable_and_offscreen_accessible() {
    use egui::accesskit::{Action, ActionRequest, Role, TreeId};

    let list = people(90);
    let ordered = sorted(&list, NameMode::Username, SortKey::FirstCommit, true);
    let expected_names: Vec<String> = ordered.iter().map(|c| c.name(NameMode::Username)).collect();

    let mut u = Ui::new();
    u.ctx.enable_accesskit();
    u.set_view(View { table: false, ..View::default() });
    let mut run_full = |events: Vec<Event>| {
        u.time += 0.25;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(ABOUT_WIDTH + 40.0, 600.0))),
            time: Some(u.time),
            events,
            ..Default::default()
        };
        let mut out = u.ctx.run_ui(input, |ui| {
            // A narrow list puts the middle contributor rows well below the 320 pt scroll area.
            ui.set_max_width(160.0);
            contributors_in(ui, &list, 1);
        });
        out.textures_delta.clear();
        out
    };
    let mut out = run_full(vec![]);
    for _ in 0..2 {
        out = run_full(vec![]);
    }
    let shapes = crate::live_tests::flat(&out.shapes);
    let mut tree = out.platform_output.accesskit_update.expect("AccessKit tree");

    for name in &expected_names {
        assert!(tree.nodes.iter().any(|(_, n)| n.role() == Role::Link && n.label() == Some(name.as_str())), "missing contributor link: {name}");
    }

    // Verify an offscreen contributor (well below the 320 pt viewport) is unpainted yet individually activatable via AccessKit.
    let offscreen = ordered[ordered.len() * 3 / 4];
    let offscreen_name = offscreen.name(NameMode::Username);
    assert!(!crate::live_tests::has_text(&shapes, &offscreen_name), "offscreen contributor must stay unpainted");
    let (offscreen_id, _) =
        tree.nodes.iter().find(|(_, n)| n.role() == Role::Link && n.label() == Some(offscreen_name.as_str())).expect("offscreen contributor link");
    let click_out = run_full(vec![Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: *offscreen_id,
        data: None,
    })]);
    let opened_urls: Vec<String> = click_out
        .platform_output
        .commands
        .into_iter()
        .filter_map(|cmd| match cmd {
            egui::OutputCommand::OpenUrl(open) => Some(open.url),
            _ => None,
        })
        .collect();
    assert_eq!(opened_urls, [format!("https://github.com/{}", offscreen.login)], "AccessKit click must activate the offscreen contributor link");

    // Focus the first contributor link and Tab all the way to the last contributor link.
    let (first_id, _) =
        tree.nodes.iter().find(|(_, n)| n.role() == Role::Link && n.label() == Some(expected_names[0].as_str())).expect("first contributor link");
    run_full(vec![Event::AccessKitActionRequest(ActionRequest {
        action: Action::Focus,
        target_tree: TreeId::ROOT,
        target_node: *first_id,
        data: None,
    })]);
    tree = run_full(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
    let focused_name = |t: &egui::accesskit::TreeUpdate| {
        t.nodes.iter().find(|(id, _)| *id == t.focus).and_then(|(_, n)| (n.role() == Role::Link).then(|| n.label().map(str::to_owned)).flatten())
    };
    assert_eq!(focused_name(&tree).as_deref(), Some(expected_names[0].as_str()));

    let tab = |shift: bool| {
        let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        vec![
            Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };

    let mut forward = vec![expected_names[0].clone()];
    for _ in 1..expected_names.len() {
        run_full(tab(false));
        tree = run_full(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let name = focused_name(&tree).expect("Tab stayed on a contributor link");
        forward.push(name);
    }
    assert_eq!(forward, expected_names, "Tab must traverse every contributor link in order");

    // Shift+Tab traverses all the way back to the first contributor link.
    let mut backward = vec![forward.last().unwrap().clone()];
    for _ in 1..expected_names.len() {
        run_full(tab(true));
        tree = run_full(vec![]).platform_output.accesskit_update.expect("AccessKit tree");
        let name = focused_name(&tree).expect("Shift+Tab stayed on a contributor link");
        backward.push(name);
    }
    backward.reverse();
    assert_eq!(backward, expected_names, "Shift+Tab must traverse every contributor link back to the first");
}

#[test]
fn grab_bag_virtualized_without_accesskit_tabs_every_link() {
    let list = people(90);
    let ordered = sorted(&list, NameMode::Username, SortKey::FirstCommit, true);
    let first_name = ordered[0].name(NameMode::Username);
    let offscreen_name = ordered[ordered.len() * 3 / 4].name(NameMode::Username);
    let last_name = ordered.last().unwrap().name(NameMode::Username);

    let mut u = Ui::new();
    u.set_view(View { table: false, ..View::default() });
    let mut run = |events: Vec<Event>| {
        u.time += 0.25;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(ABOUT_WIDTH + 40.0, 600.0))),
            time: Some(u.time),
            events,
            ..Default::default()
        };
        let mut out = u.ctx.run_ui(input, |ui| {
            ui.set_max_width(160.0);
            contributors_in(ui, &list, 1);
        });
        out.textures_delta.clear();
        crate::live_tests::flat(&out.shapes)
    };
    let mut shapes = run(vec![]);
    for _ in 0..2 {
        shapes = run(vec![]);
    }
    assert!(!crate::live_tests::has_text(&shapes, &offscreen_name), "offscreen contributor must be virtualized when AccessKit is off");

    let first_pos = crate::live_tests::text_center(&shapes, &first_name);
    let candidates: Vec<egui::Id> = u.ctx.memory(|m| m.focus_candidates().iter().map(|c| c.id).collect());
    let first_id = candidates
        .into_iter()
        .filter_map(|id| u.ctx.read_response(id).filter(|r| r.rect.contains(first_pos)).map(|r| (id, r.rect.area())))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
        .expect("first contributor candidate");
    u.ctx.memory_mut(|m| m.request_focus(first_id));
    run(vec![]);

    let tab = |shift: bool| {
        let modifiers = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        vec![
            Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers },
            Event::Key { key: egui::Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers },
        ]
    };
    let mut forward = vec![first_id];
    for _ in 1..ordered.len() {
        run(tab(false));
        run(vec![]);
        let focused = u.ctx.memory(|m| m.focused()).expect("Tab stayed on a contributor link");
        assert!(!forward.contains(&focused), "Tab must reach distinct contributor links");
        forward.push(focused);
    }
    assert_eq!(forward.len(), ordered.len());
    let _ = run(vec![]);
    shapes = run(vec![]);
    assert!(
        crate::live_tests::has_text(&shapes, &last_name),
        "last contributor {last_name:?} must scroll into view; visible texts: {:?}",
        crate::live_tests::texts(&shapes).into_iter().map(|(t, _, _)| t).collect::<Vec<_>>()
    );

    let mut backward = vec![*forward.last().unwrap()];
    for _ in 1..ordered.len() {
        run(tab(true));
        run(vec![]);
        backward.push(u.ctx.memory(|m| m.focused()).expect("Shift+Tab stayed on a contributor link"));
    }
    backward.reverse();
    assert_eq!(backward, forward, "Shift+Tab must revisit every virtualized contributor link in reverse");
}
