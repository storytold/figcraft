//! Dragging rows in the layers panel, driven through egui headless: holding over a collapsed
//! frame opens it, a layer can't be dropped into itself, Escape cancels, and the list scrolls at
//! its edges.

use egui::{Event, Pos2, RawInput, Rect, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, NoServices};

pub(crate) struct Ui {
    pub(crate) ctx: egui::Context,
    pub(crate) app: FigApp,
    time: f64,
    /// The test screen's size (1440 x 900 unless a test shrinks it).
    pub(crate) screen: egui::Vec2,
}

impl Ui {
    pub(crate) fn new(s: Session) -> Self {
        let mut u =
            Self { ctx: crate::framework::headless_context(), app: FigApp::new(s, Box::new(NoServices)), time: 0.0, screen: vec2(1440.0, 900.0) };
        for _ in 0..3 {
            u.frame(vec![]);
        }
        u
    }

    pub(crate) fn frame(&mut self, events: Vec<Event>) {
        self.frame_output(events);
    }

    /// [`Self::frame`], returning what egui output (the AccessKit tree when it's enabled).
    pub(crate) fn frame_output(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.frame_with(events, Default::default())
    }

    /// [`Self::frame_output`] with `modifiers` held.
    pub(crate) fn frame_with(&mut self, mut events: Vec<Event>, modifiers: egui::Modifiers) -> egui::FullOutput {
        events.insert(0, Event::ModifiersChanged(modifiers));
        self.frame_raw(RawInput { events, ..Default::default() })
    }

    /// One frame of `raw` input (files dropped on or hovered over the window, say), on the test
    /// screen and clock.
    pub(crate) fn frame_raw(&mut self, raw: RawInput) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        self.app.clock.set_test_now(Some(self.time));
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)), time: Some(self.time), ..raw };
        let app = &mut self.app;
        // As the shells do: the runtime gets FigCraft's frame input before the frame.
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
        out
    }

    /// One frame that egui reruns as a discarded pass (the returned output is the presented pass).
    ///
    /// The rerun sees the same `RawInput`; the custom text editor must not apply its events twice,
    /// and the IME descriptor of the presented pass must still describe the first pass's result.
    pub(crate) fn frame_raw_with_discard(&mut self, raw: RawInput) -> egui::FullOutput {
        self.time += 1.0 / 60.0;
        self.app.clock.set_test_now(Some(self.time));
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), ..raw };
        let Ui { ctx, app, .. } = self;
        app.before_input(ctx);
        let mut out = ctx.run_ui(input, |ui| {
            app.ui(ui);
            if ui.ctx().current_pass_index() == 0 {
                ui.ctx().request_discard("ime test: exercise a discarded pass");
            }
        });
        out.textures_delta.clear();
        out
    }

    /// Move the harness time (and the app's monotonic clock) forward, e.g. past a deadline; the
    /// next frame continues from here.
    pub(crate) fn advance_clock(&mut self, secs: f64) {
        self.time = secs;
        self.app.clock.set_test_now(Some(secs));
    }

    /// The middle of `id`'s row in the layers panel (found by hovering down the panel).
    pub(crate) fn row_at(&mut self, id: NodeId) -> Pos2 {
        let mut hits = Vec::new();
        for y in (60..900).step_by(2) {
            let p = Pos2::new(150.0, y as f32);
            // The panel only sets the hover when a row is under the pointer.
            self.app.session.ds_mut().unwrap().hover = None;
            self.frame(vec![Event::PointerMoved(p)]);
            if self.app.session.ds().unwrap().hover == Some(id) {
                hits.push(p.y);
            } else if !hits.is_empty() {
                break;
            }
        }
        assert!(!hits.is_empty(), "no row for {id:?}");
        Pos2::new(150.0, (hits[0] + hits[hits.len() - 1]) / 2.0)
    }

    pub(crate) fn button(&mut self, p: Pos2, pressed: bool) {
        self.frame(vec![
            Event::PointerMoved(p),
            Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
        ]);
    }

    /// Press on `from` and move to `to` in small steps (a drag, not yet released).
    pub(crate) fn drag_to(&mut self, from: Pos2, to: Pos2) {
        self.button(from, true);
        for k in 1..=10 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
        }
    }
}

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A frame with one child (collapsed in the panel) and a rectangle beside it.
fn setup() -> (Ui, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let frame = id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let child = id(s.execute("node.create", &json!({"type": "ellipse", "parent": frame, "x": 10, "y": 10, "width": 10, "height": 10})).unwrap());
    let rect = id(s.execute("node.create", &json!({"type": "rectangle", "x": 200, "y": 0, "width": 10, "height": 10})).unwrap());
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.clear();
    u.frame(vec![]);
    (u, frame, child, rect)
}

#[test]
fn vertical_auto_layout_layers_follow_the_canvas_before_and_after_a_drop() {
    let mut s = Session::new();
    let frame = id(s.execute("node.create", &json!({"type": "frame", "width": 180, "height": 160, "props": {"layout": "vertical"}})).unwrap());
    let rect = |s: &mut Session, name: &str| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": frame, "width": 80, "height": 30, "name": name})).unwrap())
    };
    let first = rect(&mut s, "First");
    let second = rect(&mut s, "Second");
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(frame);
    let canvas_top = |u: &Ui, id: NodeId| u.app.session.doc().unwrap().world_bounds(id).unwrap().y0;
    assert!(canvas_top(&u, first) < canvas_top(&u, second));
    let (top, bottom) = (u.row_at(first), u.row_at(second));
    assert!(top.y < bottom.y, "the Layers panel follows the vertical flow");

    let above_first = top - vec2(0.0, 4.0);
    u.drag_to(bottom, above_first);
    u.button(above_first, false);
    assert!(canvas_top(&u, second) < canvas_top(&u, first), "dropping above moves it up on the canvas");
    assert!(u.row_at(second).y < u.row_at(first).y, "the Layers order follows the drop");

    u.app.run("select.set", json!({"ids": [second]}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let press = |u: &mut Ui, key| {
        u.frame(
            [true, false]
                .into_iter()
                .map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() })
                .collect(),
        );
    };
    for _ in 0..4 {
        press(&mut u, egui::Key::F6);
        if u.app.ui.nav.region == crate::a11y::Region::Layers {
            break;
        }
    }
    assert_eq!(u.app.ui.nav.region, crate::a11y::Region::Layers);
    press(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![first]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "First");
}

#[test]
fn grouped_drop_between_vertical_and_stacked_rows_keeps_the_visible_order() {
    for source_vertical in [true, false] {
        let mut s = Session::new();
        let container = |s: &mut Session, x, vertical| {
            let props = if vertical { json!({"layout": "vertical"}) } else { json!({}) };
            id(s.execute("node.create", &json!({"type": "frame", "x": x, "width": 180, "height": 160, "props": props})).unwrap())
        };
        let source = container(&mut s, 0, source_vertical);
        let target = container(&mut s, 240, !source_vertical);
        let rect = |s: &mut Session, parent, name| {
            id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "width": 80, "height": 30, "name": name})).unwrap())
        };
        let (a, b) = if source_vertical {
            (rect(&mut s, source, "A"), rect(&mut s, source, "B"))
        } else {
            let b = rect(&mut s, source, "B");
            (rect(&mut s, source, "A"), b)
        };
        let c = rect(&mut s, target, "C");
        s.execute("select.set", &json!({"ids": [b, a]})).unwrap();
        let mut u = Ui::new(s);
        u.app.ui.expanded.extend([source, target]);
        let top = u.row_at(a);
        assert!(top.y < u.row_at(b).y);
        let above_c = u.row_at(c) - vec2(0.0, 4.0);
        u.drag_to(top, above_c);
        u.button(above_c, false);

        let (a_row, b_row, c_row) = (u.row_at(a), u.row_at(b), u.row_at(c));
        assert!(a_row.y < b_row.y && b_row.y < c_row.y, "A, B, C in the destination (source vertical: {source_vertical})");
        let doc = u.app.session.doc().unwrap();
        assert!(doc.node(source).unwrap().children.is_empty());
        let want = if source_vertical { vec![c, b, a] } else { vec![a, b, c] };
        assert_eq!(doc.node(target).unwrap().children, want);

        u.app.run("edit.undo", json!({}));
        let doc = u.app.session.doc().unwrap();
        assert_eq!(doc.node(a).unwrap().parent, Some(source));
        assert_eq!(doc.node(b).unwrap().parent, Some(source));
        assert_eq!(doc.node(target).unwrap().children, vec![c]);
    }
}

#[test]
fn holding_over_a_collapsed_frame_opens_it_and_dropping_moves_the_layer_in() {
    let (mut u, frame, child, rect) = setup();
    let (r, f) = (u.row_at(rect), u.row_at(frame));
    u.drag_to(r, f);
    assert!(!u.app.ui.expanded.contains(&frame));
    // Hold for a second over the middle of the frame's row.
    for _ in 0..60 {
        u.frame(vec![Event::PointerMoved(f)]);
    }
    assert!(u.app.ui.expanded.contains(&frame), "spring-loaded open");
    u.button(f, false);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(rect).unwrap().parent, Some(frame), "dropped into the frame");
    assert!(doc.node(frame).unwrap().children.contains(&child));
}

#[test]
fn a_layer_cant_drop_into_its_own_child_and_escape_cancels() {
    let (mut u, frame, child, rect) = setup();
    u.app.ui.expanded.insert(frame);
    u.frame(vec![]);
    let (f, c) = (u.row_at(frame), u.row_at(child));
    let parent_before = u.app.session.doc().unwrap().node(frame).unwrap().parent;
    u.drag_to(f, c);
    u.button(c, false);
    assert_eq!(u.app.session.doc().unwrap().node(frame).unwrap().parent, parent_before, "not moved into itself");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
    // Escape during a drag: releasing over a target then does nothing.
    let (r, f) = (u.row_at(rect), u.row_at(frame));
    u.drag_to(r, f);
    u.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    u.button(f, false);
    assert_ne!(u.app.session.doc().unwrap().node(rect).unwrap().parent, Some(frame));
}

#[test]
fn dropping_layers_on_another_page_moves_them_there() {
    let (mut u, _frame, _child, rect) = setup();
    let p1 = u.app.session.page().unwrap();
    let p2 = id(u.app.session.execute("page.add", &json!({})).unwrap());
    u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
    u.frame(vec![]);
    // Find Page 2's row in the Pages list: the click that switches to it.
    let mut at = None;
    for y in (90..400).step_by(4) {
        let p = Pos2::new(150.0, y as f32);
        u.button(p, true);
        u.button(p, false);
        if u.app.session.page().unwrap() == p2 {
            // Rows are 32 high: aim at the middle, past the hit tolerance at its edge.
            at = Some(p + vec2(0.0, 12.0));
            u.app.session.execute("page.select", &json!({"id": p1})).unwrap();
            u.frame(vec![]);
            break;
        }
    }
    let page_row = at.expect("page 2 row");
    let r = u.row_at(rect);
    u.drag_to(r, page_row);
    u.button(page_row, false);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ancestors(rect).last().copied(), Some(p2), "moved to page 2");
}

#[test]
fn the_gap_just_above_a_row_drops_above_it_so_layers_can_leave_a_group() {
    // #3069: the gaps between the rows (and above the first) took no drop, so layers couldn't be
    // put above a group's row except from inside its top edge.
    let mut s = Session::new();
    let rect =
        |s: &mut Session, x: i32| id(s.execute("node.create", &json!({"type": "rectangle", "x": x, "y": 0, "width": 10, "height": 10})).unwrap());
    let (a, b, c) = (rect(&mut s, 0), rect(&mut s, 20), rect(&mut s, 40));
    s.execute("select.none", &json!({})).unwrap();
    let page = s.page().unwrap();
    let mut u = Ui::new(s);
    let kids = |u: &Ui| u.app.session.doc().unwrap().node(page).unwrap().children.clone();
    // Just above a row's actual box (read from AccessKit so egui's 5 pt interact_radius above the
    // first row and row_at's step_by(2) sampling don't shift the probe outside the 3 pt drop slot):
    // the list shows c, b, a, and `a` goes between c and b.
    let above = |u: &mut Ui, id| {
        let target = u.row_at(id);
        u.ctx.enable_accesskit();
        let out = u.frame_output(vec![]);
        let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let row = nodes
            .iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::TreeItem)
            .filter_map(|(_, n)| n.bounds())
            .map(|b| Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32)))
            .min_by(|a, b| (a.center().y - target.y).abs().total_cmp(&(b.center().y - target.y).abs()))
            .expect("layer row in AccessKit tree");
        let p = Pos2::new(target.x, row.min.y - 1.5);
        assert!(p.y < row.min.y, "drop point must lie strictly above the row box");
        p
    };
    let (from, to) = (u.row_at(a), above(&mut u, b));
    u.drag_to(from, to);
    u.button(to, false);
    assert_eq!(kids(&u), [b, a, c], "dropped above b");
    // The issue's case: both layers of a boolean group, the page's only layer, dropped in the gap
    // above its row (between the panel's title and the list): they leave the group.
    let mut s = Session::new();
    let (a, b) = (rect(&mut s, 0), rect(&mut s, 5));
    let g = id(s.execute("bool.subtract", &json!({"ids": [a, b]})).unwrap());
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let page = s.page().unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(g);
    u.frame(vec![]);
    let (from, to) = (u.row_at(a), above(&mut u, g));
    u.drag_to(from, to);
    u.button(to, false);
    let doc = u.app.session.doc().unwrap();
    assert_eq!((doc.node(a).unwrap().parent, doc.node(b).unwrap().parent), (Some(page), Some(page)), "out of the group");
}

#[test]
fn dropping_a_layer_one_place_over_moves_it_one_place() {
    // #992: the panel drops on a gap between rows; the layer ends up in that gap.
    let mut s = Session::new();
    let rect =
        |s: &mut Session, x: i32| id(s.execute("node.create", &json!({"type": "rectangle", "x": x, "y": 0, "width": 10, "height": 10})).unwrap());
    let (a, b, c) = (rect(&mut s, 0), rect(&mut s, 20), rect(&mut s, 40));
    s.execute("select.none", &json!({})).unwrap();
    let page = s.page().unwrap();
    let mut u = Ui::new(s);
    let kids = |u: &Ui| u.app.session.doc().unwrap().node(page).unwrap().children.clone();
    // The list shows c, b, a top to bottom: `a` dragged onto the top edge of `b` goes just above it.
    let (from, to) = (u.row_at(a), u.row_at(b) - vec2(0.0, 12.0));
    u.drag_to(from, to);
    u.button(to, false);
    assert_eq!(kids(&u), [b, a, c], "dropped between b and c");
    // And `c` dragged onto the bottom edge of `a` goes just below it.
    let (from, to) = (u.row_at(c), u.row_at(a) + vec2(0.0, 12.0));
    u.drag_to(from, to);
    u.button(to, false);
    assert_eq!(kids(&u), [b, c, a], "dropped between a and b");
}

#[test]
fn horizontal_and_grid_auto_layout_layers_follow_flow_order_and_keep_order_across_mode_switches() {
    let mut s = Session::new();
    let frame = id(s.execute("node.create", &json!({"type": "frame", "width": 300, "height": 200, "props": {"layout": "vertical"}})).unwrap());
    let rect = |s: &mut Session, name: &str| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": frame, "width": 60, "height": 30, "name": name})).unwrap())
    };
    let (a, b, c) = (rect(&mut s, "A"), rect(&mut s, "B"), rect(&mut s, "C"));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(frame);

    let assert_abc_rows = |u: &mut Ui, mode: &str| {
        let (ya, yb, yc) = (u.row_at(a).y, u.row_at(b).y, u.row_at(c).y);
        assert!(ya < yb && yb < yc, "{mode}: expected A ({ya}) < B ({yb}) < C ({yc})");
    };

    // Vertical: A, B, C top to bottom.
    assert_abc_rows(&mut u, "vertical");

    // Switching to horizontal keeps panel order A, B, C (matching left-to-right canvas order).
    u.app.run("node.set", json!({"id": frame, "props": {"layout": "horizontal"}}));
    u.frame(vec![]);
    let canvas_left = |u: &Ui, id: NodeId| u.app.session.doc().unwrap().world_bounds(id).unwrap().x0;
    assert!(canvas_left(&u, a) < canvas_left(&u, b) && canvas_left(&u, b) < canvas_left(&u, c));
    assert_abc_rows(&mut u, "horizontal");

    // Switching to grid keeps panel order A, B, C (matching reading order on canvas).
    u.app.run("node.set", json!({"id": frame, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}));
    u.frame(vec![]);
    assert_abc_rows(&mut u, "grid");

    // Switching back to vertical keeps A, B, C without flipping.
    u.app.run("node.set", json!({"id": frame, "props": {"layout": "vertical"}}));
    u.frame(vec![]);
    assert_abc_rows(&mut u, "vertical again");

    // Dragging C above A in horizontal layout moves C to the left on canvas and top of panel,
    // and keyboard ArrowDown moves focus from C to A.
    u.app.run("node.set", json!({"id": frame, "props": {"layout": "horizontal"}}));
    u.frame(vec![]);
    let (a_pos, c_pos) = (u.row_at(a), u.row_at(c));
    let above_a = a_pos - vec2(0.0, 4.0);
    u.drag_to(c_pos, above_a);
    u.button(above_a, false);
    assert!(canvas_left(&u, c) < canvas_left(&u, a), "dropping C above A moves it left on canvas");
    assert!(u.row_at(c).y < u.row_at(a).y && u.row_at(a).y < u.row_at(b).y, "panel order follows drop");

    u.app.run("select.set", json!({"ids": [c]}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let press = |u: &mut Ui, key| {
        u.frame(
            [true, false]
                .into_iter()
                .map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() })
                .collect(),
        );
    };
    for _ in 0..4 {
        press(&mut u, egui::Key::F6);
        if u.app.ui.nav.region == crate::a11y::Region::Layers {
            break;
        }
    }
    assert_eq!(u.app.ui.nav.region, crate::a11y::Region::Layers);
    press(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![a]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "A");

    // Dragging B above C in grid layout moves B to the first grid cell (row 1, col 1).
    u.app.run("node.set", json!({"id": frame, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}));
    u.frame(vec![]);
    let (c_pos, b_pos) = (u.row_at(c), u.row_at(b));
    let above_c = c_pos - vec2(0.0, 4.0);
    u.drag_to(b_pos, above_c);
    u.button(above_c, false);
    assert_eq!(u.app.session.doc().unwrap().node(frame).unwrap().children, vec![b, c, a]);
    assert!(u.row_at(b).y < u.row_at(c).y && u.row_at(c).y < u.row_at(a).y);
}

#[test]
fn grouped_drop_between_horizontal_or_grid_and_stacked_keeps_visible_order() {
    for mode in ["horizontal", "grid"] {
        for source_flow in [true, false] {
            let mut s = Session::new();
            let container = |s: &mut Session, x, flow| {
                let props = if flow {
                    if mode == "grid" { json!({"layout": "grid", "gridColumns": 2, "gridRows": 2}) } else { json!({"layout": "horizontal"}) }
                } else {
                    json!({})
                };
                id(s.execute("node.create", &json!({"type": "frame", "x": x, "width": 200, "height": 160, "props": props})).unwrap())
            };
            let source = container(&mut s, 0, source_flow);
            let target = container(&mut s, 260, !source_flow);
            let rect = |s: &mut Session, parent, name| {
                id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "width": 50, "height": 30, "name": name})).unwrap())
            };
            let (a, b) = if source_flow {
                (rect(&mut s, source, "A"), rect(&mut s, source, "B"))
            } else {
                let b = rect(&mut s, source, "B");
                (rect(&mut s, source, "A"), b)
            };
            let c = rect(&mut s, target, "C");
            s.execute("select.set", &json!({"ids": [b, a]})).unwrap();
            let mut u = Ui::new(s);
            u.app.ui.expanded.extend([source, target]);
            let top = u.row_at(a);
            assert!(top.y < u.row_at(b).y, "{mode} (source_flow={source_flow}): A above B");
            let above_c = u.row_at(c) - vec2(0.0, 4.0);
            u.drag_to(top, above_c);
            u.button(above_c, false);

            let (a_row, b_row, c_row) = (u.row_at(a), u.row_at(b), u.row_at(c));
            assert!(a_row.y < b_row.y && b_row.y < c_row.y, "{mode} (source_flow={source_flow}): A, B, C visible order");
            let doc = u.app.session.doc().unwrap();
            assert!(doc.node(source).unwrap().children.is_empty());
            let want = if source_flow { vec![c, b, a] } else { vec![a, b, c] };
            assert_eq!(doc.node(target).unwrap().children, want);

            u.app.run("edit.undo", json!({}));
            let doc = u.app.session.doc().unwrap();
            assert_eq!(doc.node(a).unwrap().parent, Some(source));
            assert_eq!(doc.node(b).unwrap().parent, Some(source));
            assert_eq!(doc.node(target).unwrap().children, vec![c]);
        }
    }
}

fn grid_reading_cells(u: &Ui, grid: NodeId) -> Vec<(NodeId, usize, usize)> {
    let doc = u.app.session.doc().unwrap();
    let mut cells = figcraft_layout::grid_geometry(doc, grid).expect("grid geometry").cells;
    cells.sort_by_key(|c| (c.row, c.column));
    for pair in cells.windows(2) {
        let (b0, b1) = (doc.world_bounds(pair[0].id).unwrap(), doc.world_bounds(pair[1].id).unwrap());
        if pair[0].row == pair[1].row {
            assert!(b0.x0 < b1.x0, "same row: {:?} ({}) must sit left of {:?} ({})", pair[0].id, b0.x0, pair[1].id, b1.x0);
        } else {
            assert!(b0.y0 < b1.y0, "later row: {:?} ({}) must sit above {:?} ({})", pair[0].id, b0.y0, pair[1].id, b1.y0);
        }
    }
    cells.into_iter().map(|c| (c.id, c.row, c.column)).collect()
}

fn panel_order(u: &mut Ui, ids: &[NodeId]) -> Vec<NodeId> {
    let mut rows: Vec<(f32, NodeId)> = ids.iter().map(|&i| (u.row_at(i).y, i)).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in rows.windows(2) {
        assert!(pair[0].0 < pair[1].0, "distinct panel row y positions: {rows:?}");
    }
    rows.into_iter().map(|(_, i)| i).collect()
}

#[test]
fn anchored_grid_layers_follow_canvas_reading_order_with_non_flow_siblings_and_keyboard_a11y() {
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Grid", "width": 240, "height": 180, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}),
        )
        .unwrap());
    let rect = |s: &mut Session, name: &str, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": grid, "width": 60, "height": 30, "name": name, "props": props})).unwrap())
    };
    // Stored order: [AbsTop, A (anchored col 1), HiddenMid, B (auto -> col 0, row 0), C (auto -> col 0, row 1)].
    let abs_top = rect(&mut s, "AbsTop", json!({"absolute": true}));
    let a = rect(&mut s, "A", json!({"gridColumn": 1}));
    let hidden_mid = rect(&mut s, "HiddenMid", json!({"visible": false}));
    let b = rect(&mut s, "B", json!({}));
    let c = rect(&mut s, "C", json!({}));
    s.execute("select.none", &json!({})).unwrap();

    assert_eq!(s.doc().unwrap().node(grid).unwrap().children, vec![abs_top, a, hidden_mid, b, c]);

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.ctx.enable_accesskit();
    u.frame(vec![]);

    // On canvas, B auto-fills (row 0, col 0), A sits at anchored (row 0, col 1), C auto-fills (row 1, col 0).
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);

    // In the Layers panel, in-flow children appear in reading order [B, A, C] while non-flow
    // children keep their slots without losing or duplicating any child.
    let all = [abs_top, a, hidden_mid, b, c];
    assert_eq!(panel_order(&mut u, &all), vec![abs_top, b, hidden_mid, a, c]);

    // AccessKit tree items and keyboard ArrowDown/ArrowUp follow the exact same order.
    let out = u.frame_output(vec![]);
    let mut tree_items: Vec<(f64, String)> = out
        .platform_output
        .accesskit_update
        .expect("AccessKit update")
        .nodes
        .into_iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::TreeItem)
        .filter_map(|(_, n)| Some((n.bounds()?.y0, n.label()?.to_string())))
        .collect();
    tree_items.sort_by(|x, y| x.0.total_cmp(&y.0));
    let labels: Vec<&str> = tree_items.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(labels, vec!["Grid", "AbsTop", "B", "HiddenMid", "A", "C"]);

    u.app.run("select.set", json!({"ids": [b]}));
    u.frame(vec![]);
    let press = |u: &mut Ui, key| {
        u.frame(
            [true, false]
                .into_iter()
                .map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() })
                .collect(),
        );
    };
    for _ in 0..4 {
        press(&mut u, egui::Key::F6);
        if u.app.ui.nav.region == crate::a11y::Region::Layers {
            break;
        }
    }
    assert_eq!(u.app.ui.nav.region, crate::a11y::Region::Layers);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "B");
    press(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![hidden_mid]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "HiddenMid");
    press(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![a]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "A");
    press(&mut u, egui::Key::ArrowDown);
    u.frame(vec![]);
    assert_eq!(u.app.session.selection(), vec![c]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "C");
}

#[test]
fn dropping_anchored_or_unanchored_grid_layers_matches_canvas_reading_order_and_undoes_in_one_step() {
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Grid", "width": 240, "height": 180, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}),
        )
        .unwrap());
    let rect = |s: &mut Session, name: &str, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": grid, "width": 60, "height": 30, "name": name, "props": props})).unwrap())
    };
    // Stored [A, B, C]; A is anchored to (col=1, row=0), so canvas & panel reading order is [B, A, C].
    let a = rect(&mut s, "A", json!({"gridColumn": 1, "gridRow": 0}));
    let b = rect(&mut s, "B", json!({}));
    let c = rect(&mut s, "C", json!({}));
    s.execute("select.none", &json!({})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);

    let anchors = |u: &Ui, i: NodeId| {
        let cl = &u.app.session.doc().unwrap().node(i).unwrap().child_layout;
        (cl.grid_column, cl.grid_row)
    };
    let check_initial = |u: &mut Ui| {
        assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, c]);
        assert_eq!(anchors(u, a), (Some(1), Some(0)));
        assert_eq!(grid_reading_cells(u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);
        assert_eq!(panel_order(u, &[a, b, c]), vec![b, a, c]);
    };
    check_initial(&mut u);

    // 1. Drag the anchored child A above B -> both canvas and panel become [A, B, C], and one undo restores everything.
    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, b_pos) = (u.row_at(a), u.row_at(b));
    let above_b = b_pos - vec2(0.0, 4.0);
    u.drag_to(a_pos, above_b);
    u.button(above_b, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert_eq!(grid_reading_cells(&u, grid), vec![(a, 0, 0), (b, 0, 1), (c, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![a, b, c]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    check_initial(&mut u);

    // 2. Drag unanchored B below anchored A -> both canvas and panel become [A, B, C], and one undo restores everything.
    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, b_pos) = (u.row_at(a), u.row_at(b));
    let below_a = a_pos + vec2(0.0, 6.0);
    u.drag_to(b_pos, below_a);
    u.button(below_a, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert_eq!(grid_reading_cells(&u, grid), vec![(a, 0, 0), (b, 0, 1), (c, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![a, b, c]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    check_initial(&mut u);

    // 3. Drag unanchored C above anchored A (between B and A, while stored order was [A, B, C]) ->
    // both canvas and panel become [B, C, A], and one undo restores [A, B, C] + A's anchor.
    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, c_pos) = (u.row_at(a), u.row_at(c));
    let above_a = a_pos - vec2(0.0, 4.0);
    u.drag_to(c_pos, above_a);
    u.button(above_a, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (c, 0, 1), (a, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![b, c, a]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    check_initial(&mut u);

    // 4. Both B and A anchored (e.g. after canvas cell placement): B at (0, 0), A at (1, 0).
    // Dragging A above B swaps them to [A, B, C] on both canvas and panel, and one undo restores both anchors.
    u.app.run("node.set", json!({"id": b, "props": {"gridColumn": 0, "gridRow": 0}}));
    u.frame(vec![]);
    assert_eq!(anchors(&u, b), (Some(0), Some(0)));
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![b, a, c]);

    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, b_pos) = (u.row_at(a), u.row_at(b));
    let above_b = b_pos - vec2(0.0, 4.0);
    u.drag_to(a_pos, above_b);
    u.button(above_b, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert_eq!(grid_reading_cells(&u, grid), vec![(a, 0, 0), (b, 0, 1), (c, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![a, b, c]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(anchors(&u, a), (Some(1), Some(0)));
    assert_eq!(anchors(&u, b), (Some(0), Some(0)));
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![b, a, c]);

    // 5. Non-conflicting sparse anchor stays pinned when auto-placed siblings reorder before it,
    // and dropping an anchored (0, 0) layer into another grid below a row lands below it instead
    // of hijacking (0, 0) from its old parent's anchor.
    let grid2 = id(u
        .app
        .run("node.create", json!({"type": "frame", "name": "Grid2", "x": 300, "width": 300, "height": 180, "props": {"layout": "grid", "gridColumns": 3, "gridRows": 2}}))
        .unwrap());
    let mk2 = |u: &mut Ui, name: &str, props: serde_json::Value| {
        id(u.app.run("node.create", json!({"type": "rectangle", "parent": grid2, "width": 50, "height": 30, "name": name, "props": props})).unwrap())
    };
    let card1 = mk2(&mut u, "Card1", json!({}));
    let card2 = mk2(&mut u, "Card2", json!({}));
    let footer = mk2(&mut u, "Footer", json!({"gridColumn": 2, "gridRow": 1}));
    u.app.run("select.none", json!({}));
    u.app.ui.expanded.insert(grid2);
    u.frame(vec![]);

    let (c1_pos, c2_pos) = (u.row_at(card1), u.row_at(card2));
    let above_c1 = c1_pos - vec2(0.0, 4.0);
    u.drag_to(c2_pos, above_c1);
    u.button(above_c1, false);
    assert_eq!(anchors(&u, footer), (Some(2), Some(1)), "non-conflicting sparse anchor preserved");
    assert_eq!(grid_reading_cells(&u, grid2), vec![(card2, 0, 0), (card1, 0, 1), (footer, 1, 2)]);
    assert_eq!(panel_order(&mut u, &[card1, card2, footer]), vec![card2, card1, footer]);

    // Drag B (anchored to (0, 0) in `grid`) below `card1` in `grid2`: B lands at (0, 2) before Footer.
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, c1_pos) = (u.row_at(b), u.row_at(card1));
    let below_c1 = c1_pos + vec2(0.0, 6.0);
    u.drag_to(b_pos, below_c1);
    u.button(below_c1, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert_eq!(anchors(&u, b), (None, None));
    assert_eq!(anchors(&u, footer), (Some(2), Some(1)));
    assert_eq!(grid_reading_cells(&u, grid2), vec![(card2, 0, 0), (card1, 0, 1), (b, 0, 2), (footer, 1, 2)]);
    assert_eq!(panel_order(&mut u, &[card2, card1, b, footer]), vec![card2, card1, b, footer]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(b).unwrap().parent, Some(grid));
    assert_eq!(anchors(&u, b), (Some(0), Some(0)));
}

#[test]
fn dragging_anchored_default_content_out_of_instance_grid_slot_into_frames_succeeds_and_clears_anchors() {
    let mut s = Session::new();
    let card_frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 260, "height": 140, "name": "Card"})).unwrap());
    let slot = id(s
        .execute(
            "frame.create",
            &json!({"x": 10, "y": 10, "width": 240, "height": 120, "parent": card_frame, "name": "Content", "props": {"layout": "grid", "gridColumns": 2, "gridRows": 1}}),
        )
        .unwrap());
    let _ph_main = id(s
        .execute(
            "shape.rectangle",
            &json!({"x": 0, "y": 0, "width": 60, "height": 30, "parent": slot, "props": {"name": "Placeholder", "gridColumn": 1, "gridRow": 0}}),
        )
        .unwrap());
    let comp = id(s.execute("component.create", &json!({"ids": [card_frame]})).unwrap());
    s.execute("component.makeSlot", &json!({"id": slot})).unwrap();

    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 320, "y": 0})).unwrap());
    let plain_dest = id(s.execute("frame.create", &json!({"x": 640, "y": 0, "width": 200, "height": 120, "name": "PlainDest"})).unwrap());
    let grid_dest = id(s
        .execute(
            "frame.create",
            &json!({"x": 900, "y": 0, "width": 200, "height": 120, "name": "GridDest", "props": {"layout": "grid", "gridColumns": 2, "gridRows": 1}}),
        )
        .unwrap());
    let grid_seed = id(s
        .execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 50, "height": 30, "parent": grid_dest, "props": {"name": "Seed"}}))
        .unwrap());
    s.execute("select.none", &json!({})).unwrap();

    let slot_inst = s.doc().unwrap().node(inst).unwrap().children[0];
    let ph_inst = s.doc().unwrap().node(slot_inst).unwrap().children[0];
    assert_eq!(
        {
            let cl = &s.doc().unwrap().node(ph_inst).unwrap().child_layout;
            (cl.grid_column, cl.grid_row)
        },
        (Some(1), Some(0))
    );

    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([inst, slot_inst, plain_dest, grid_dest]);
    u.frame(vec![]);

    let anchors = |u: &Ui, i: NodeId| {
        let cl = &u.app.session.doc().unwrap().node(i).unwrap().child_layout;
        (cl.grid_column, cl.grid_row)
    };

    // 1. Drag anchored default content out of the unedited instance's grid slot into a non-grid frame.
    let undo_before = u.app.session.undo_depth().0;
    let (from, to) = (u.row_at(ph_inst), u.row_at(plain_dest));
    u.drag_to(from, to);
    u.button(to, false);
    assert!(u.app.ui.last_error.is_none(), "expected no error, got {:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(u.app.session.doc().unwrap().node(ph_inst).unwrap().parent, Some(plain_dest));
    assert_eq!(anchors(&u, ph_inst), (None, None));

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(ph_inst).unwrap().parent, Some(slot_inst));
    assert_eq!(anchors(&u, ph_inst), (Some(1), Some(0)));

    // 2. Drag anchored default content out of the unedited instance's grid slot into another grid frame below `Seed`.
    let undo_before = u.app.session.undo_depth().0;
    let (from, below_seed) = (u.row_at(ph_inst), u.row_at(grid_seed) + vec2(0.0, 6.0));
    u.drag_to(from, below_seed);
    u.button(below_seed, false);
    assert!(u.app.ui.last_error.is_none(), "expected no error, got {:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(u.app.session.doc().unwrap().node(ph_inst).unwrap().parent, Some(grid_dest));
    assert_eq!(anchors(&u, ph_inst), (None, None));
    assert_eq!(grid_reading_cells(&u, grid_dest), vec![(grid_seed, 0, 0), (ph_inst, 0, 1)]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(ph_inst).unwrap().parent, Some(slot_inst));
    assert_eq!(anchors(&u, ph_inst), (Some(1), Some(0)));
}

#[test]
fn dragging_anchored_child_to_non_grid_parent_clears_anchors_and_multiselect_grid_drop_keeps_non_flow_anchors() {
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Grid", "width": 240, "height": 180, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}),
        )
        .unwrap());
    let vertical = id(s
        .execute("node.create", &json!({"type": "frame", "name": "Vertical", "x": 300, "width": 180, "height": 160, "props": {"layout": "vertical"}}))
        .unwrap());
    let rect = |s: &mut Session, parent: NodeId, name: &str, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "width": 60, "height": 30, "name": name, "props": props}))
            .unwrap())
    };
    let a = rect(&mut s, grid, "A", json!({"gridColumn": 1, "gridRow": 0}));
    let b = rect(&mut s, grid, "B", json!({}));
    let c = rect(&mut s, grid, "C", json!({}));
    let hidden_anchored = rect(&mut s, grid, "HiddenAnchored", json!({"visible": false, "gridColumn": 1, "gridRow": 1}));
    let v1 = rect(&mut s, vertical, "V1", json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([grid, vertical]);
    u.frame(vec![]);

    let anchors = |u: &Ui, i: NodeId| {
        let cl = &u.app.session.doc().unwrap().node(i).unwrap().child_layout;
        (cl.grid_column, cl.grid_row)
    };

    // (a) Drag anchored child A out of a normal grid into a non-grid parent: clears gridColumn/gridRow and undoes cleanly.
    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, below_v1) = (u.row_at(a), u.row_at(v1) + vec2(0.0, 6.0));
    u.drag_to(a_pos, below_v1);
    u.button(below_v1, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().parent, Some(vertical));
    assert_eq!(anchors(&u, a), (None, None));

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().parent, Some(grid));
    assert_eq!(anchors(&u, a), (Some(1), Some(0)));

    // (b) Multi-select drag [A, C, HiddenAnchored] above B within the grid:
    // in-flow reading order becomes [A, C, B], A's flow anchor clears, while HiddenAnchored keeps its anchor.
    u.app.run("select.set", json!({"ids": [a, c, hidden_anchored]}));
    u.frame(vec![]);
    let undo_before = u.app.session.undo_depth().0;
    let (a_pos, above_b) = (u.row_at(a), u.row_at(b) - vec2(0.0, 4.0));
    u.drag_to(a_pos, above_b);
    u.button(above_b, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(anchors(&u, a), (None, None));
    assert_eq!(anchors(&u, hidden_anchored), (Some(1), Some(1)), "non-flow hidden sibling keeps its anchor");
    assert_eq!(grid_reading_cells(&u, grid), vec![(a, 0, 0), (c, 0, 1), (b, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c, hidden_anchored]), vec![a, c, hidden_anchored, b]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(anchors(&u, a), (Some(1), Some(0)));
    assert_eq!(anchors(&u, hidden_anchored), (Some(1), Some(1)));
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);
    assert_eq!(panel_order(&mut u, &[a, b, c, hidden_anchored]), vec![b, a, c, hidden_anchored]);
}

#[test]
fn dropping_into_grid_preserves_untouched_sibling_order_and_mask_runs() {
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Grid", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let rect = |s: &mut Session, parent: Option<NodeId>, name: &str, x: i32, props: serde_json::Value| {
        let mut p = json!({"type": "rectangle", "x": x, "width": 60, "height": 30, "name": name, "props": props});
        if let Some(pid) = parent {
            p["parent"] = json!(pid);
        }
        id(s.execute("node.create", &p).unwrap())
    };
    // Stored [A, B, C]: A is a visible mask anchored in the top-right cell (col 1, row 0).
    // Panel displays [B, A, C], while paint runs follow stored order and mask B and C with A.
    let a = rect(&mut s, Some(grid), "A", 0, json!({"isMask": true, "gridColumn": 1, "gridRow": 0}));
    let b = rect(&mut s, Some(grid), "B", 0, json!({}));
    let c = rect(&mut s, Some(grid), "C", 0, json!({}));
    let d = rect(&mut s, None, "D", 320, json!({}));
    let e = rect(&mut s, None, "E", 400, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);

    let check_runs = |u: &Ui, want: std::ops::Range<usize>| {
        let doc = u.app.session.doc().unwrap();
        assert_eq!(doc.paint_runs(doc.node(grid).unwrap()), std::slice::from_ref(&want));
    };
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, c]);
    assert_eq!(panel_order(&mut u, &[a, b, c]), vec![b, a, c]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);
    check_runs(&u, 0..3);

    // Dropping D above B requests [D, B, A, C]. No insertion alone works, even with A unanchored.
    let before = u.app.session.doc().unwrap().clone();
    let undo_before = u.app.session.undo_depth().0;
    let (d_pos, above_b) = (u.row_at(d), u.row_at(b) - vec2(0.0, 4.0));
    u.drag_to(d_pos, above_b);
    u.button(above_b, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(panel_order(&mut u, &[a, b, c, d]), vec![d, b, a, c]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(d, 0, 0), (b, 0, 1), (a, 1, 0), (c, 1, 1)]);
    let doc = u.app.session.doc().unwrap();
    let frame = doc.node(grid).unwrap();
    assert!(doc.paint_runs(frame).into_iter().any(|run| frame.children[run] == [a, b, c]));

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);

    // 1. Append unrelated D below C: untouched [A, B, C] stays in stored order so A still masks B.
    let undo_before = u.app.session.undo_depth().0;
    let (d_pos, below_c) = (u.row_at(d), u.row_at(c) + vec2(0.0, 6.0));
    u.drag_to(d_pos, below_c);
    u.button(below_c, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, c, d]);
    assert_eq!(panel_order(&mut u, &[a, b, c, d]), vec![b, a, c, d]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0), (d, 1, 1)]);
    let a_node = u.app.session.doc().unwrap().node(a).unwrap();
    assert!(a_node.is_mask);
    assert_eq!((a_node.child_layout.grid_column, a_node.child_layout.grid_row), (Some(1), Some(0)));
    check_runs(&u, 0..4);

    // 2. Drop unrelated E between A and C (below A): [A, B, C, D] stays in stored order [A, B, E, C, D].
    let (e_pos, below_a) = (u.row_at(e), u.row_at(a) + vec2(0.0, 6.0));
    u.drag_to(e_pos, below_a);
    u.button(below_a, false);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, e, c, d]);
    assert_eq!(panel_order(&mut u, &[a, b, e, c, d]), vec![b, a, e, c, d]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (e, 1, 0), (c, 1, 1), (d, 2, 0)]);
    check_runs(&u, 0..5);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, c, d]);
    check_runs(&u, 0..4);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, b, c]);
    check_runs(&u, 0..3);

    // 3. Drop non-flow (absolute) Badge between B and A on [A(mask, 1,0), B, C]:
    // stored candidate si=1 ([A, Badge, B, C]) keeps [A, B, C] order, panel [B, Badge, A, C], and B masked by A.
    let badge = id(u
        .app
        .run("node.create", json!({"type": "rectangle", "x": 480, "width": 20, "height": 20, "name": "Badge", "props": {"absolute": true}}))
        .unwrap());
    u.app.run("select.none", json!({}));
    u.frame(vec![]);
    let (badge_pos, below_b) = (u.row_at(badge), u.row_at(b) + vec2(0.0, 6.0));
    u.drag_to(badge_pos, below_b);
    u.button(below_b, false);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, badge, b, c]);
    assert_eq!(panel_order(&mut u, &[a, badge, b, c]), vec![b, badge, a, c]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (a, 0, 1), (c, 1, 0)]);
    let a_node = u.app.session.doc().unwrap().node(a).unwrap();
    assert!(a_node.is_mask);
    assert_eq!((a_node.child_layout.grid_column, a_node.child_layout.grid_row), (Some(1), Some(0)));
    check_runs(&u, 0..4);
}

#[test]
fn dropping_into_grid_with_hidden_sibling_preserves_mask_run() {
    let rect = |s: &mut Session, parent: Option<NodeId>, name: &str, x: i32, props: serde_json::Value| {
        let mut p = json!({"type": "rectangle", "x": x, "width": 60, "height": 30, "name": name, "props": props});
        if let Some(pid) = parent {
            p["parent"] = json!(pid);
        }
        id(s.execute("node.create", &p).unwrap())
    };
    // 0b. With a hidden sibling between mask A and automatic B ([A, H, B] -> panel [B, H, A]),
    // dropping external automatic D below B must land at [B, D, H, A] while keeping B masked by A.
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridHiddenMask", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let a = rect(&mut s, Some(grid), "A", 0, json!({"isMask": true, "gridColumn": 1, "gridRow": 0}));
    let h = rect(&mut s, Some(grid), "H", 80, json!({"visible": false}));
    let b = rect(&mut s, Some(grid), "B", 160, json!({}));
    let d = rect(&mut s, None, "D", 320, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![a, h, b]);
    assert_eq!(panel_order(&mut u, &[a, h, b]), vec![b, h, a]);

    let before = u.app.session.doc().unwrap().clone();
    let undo_before = u.app.session.undo_depth().0;
    let (d_pos, below_b) = (u.row_at(d), u.row_at(b) + vec2(0.0, 6.0));
    u.drag_to(d_pos, below_b);
    u.button(below_b, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(panel_order(&mut u, &[a, h, b, d]), vec![b, d, h, a]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(b, 0, 0), (d, 0, 1), (a, 1, 0)]);
    let doc = u.app.session.doc().unwrap();
    let frame = doc.node(grid).unwrap();
    assert!(
        doc.paint_runs(frame).into_iter().any(|run| {
            let slice = &frame.children[run];
            slice.first() == Some(&a) && slice.contains(&b)
        }),
        "B must remain inside A's mask run: {:?}",
        frame.children
    );

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
}

#[test]
fn same_grid_move_past_hidden_sibling_preserves_mask_run() {
    let rect = |s: &mut Session, parent: Option<NodeId>, name: &str, x: i32, props: serde_json::Value| {
        let mut p = json!({"type": "rectangle", "x": x, "width": 60, "height": 30, "name": name, "props": props});
        if let Some(pid) = parent {
            p["parent"] = json!(pid);
        }
        id(s.execute("node.create", &p).unwrap())
    };
    // 0c. Same-grid move past a hidden sibling: stored [M, A, H, B] (automatic visible mask M,
    // A anchored at col 0 row 1, hidden H, automatic B -> panel [M, B, H, A]). Dragging B below H
    // requests [M, H, B, A] and must land there while keeping A, H, and B inside M's mask run.
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridSameMoveMask", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let m = rect(&mut s, Some(grid), "M", 0, json!({"isMask": true}));
    let a = rect(&mut s, Some(grid), "A", 80, json!({"gridColumn": 0, "gridRow": 1}));
    let h = rect(&mut s, Some(grid), "H", 160, json!({"visible": false}));
    let b = rect(&mut s, Some(grid), "B", 240, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().node(grid).unwrap().children, vec![m, a, h, b]);
    assert_eq!(panel_order(&mut u, &[m, a, h, b]), vec![m, b, h, a]);

    let before = u.app.session.doc().unwrap().clone();
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, below_h) = (u.row_at(b), u.row_at(h) + vec2(0.0, 6.0));
    u.drag_to(b_pos, below_h);
    u.button(below_h, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(panel_order(&mut u, &[m, a, h, b]), vec![m, h, b, a]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(m, 0, 0), (b, 0, 1), (a, 1, 0)]);
    let doc = u.app.session.doc().unwrap();
    let frame = doc.node(grid).unwrap();
    assert!(
        doc.paint_runs(frame).into_iter().any(|run| {
            let slice = &frame.children[run];
            slice.first() == Some(&m) && slice.contains(&a) && slice.contains(&h) && slice.contains(&b)
        }),
        "A, H, and B must remain inside M's mask run: {:?}",
        frame.children
    );

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
}

#[test]
fn dropping_into_3x2_grid_preserves_mask_run_and_anchor() {
    // 4. On a 3x2 grid stored [M(mask, 1,0), A(0,1), B, C(span=2)] (panel [B, M, A, C]),
    // dropping unanchored D between M and A (at=2) finds stored si=3 ([M, A, B, D, C]),
    // keeping untouched siblings in stored order and M's mask run over A, B, D, C.
    let mut s2 = Session::new();
    let grid3 = id(s2
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Grid3", "width": 360, "height": 180, "props": {"layout": "grid", "gridColumns": 3, "gridRows": 2}}),
        )
        .unwrap());
    let mk = |s: &mut Session, parent: Option<NodeId>, name: &str, x: i32, props: serde_json::Value| {
        let mut p = json!({"type": "rectangle", "x": x, "width": 60, "height": 30, "name": name, "props": props});
        if let Some(pid) = parent {
            p["parent"] = json!(pid);
        }
        id(s.execute("node.create", &p).unwrap())
    };
    let m = mk(&mut s2, Some(grid3), "M", 0, json!({"isMask": true, "gridColumn": 1, "gridRow": 0}));
    let a2 = mk(&mut s2, Some(grid3), "A", 0, json!({"gridColumn": 0, "gridRow": 1}));
    let b2 = mk(&mut s2, Some(grid3), "B", 0, json!({}));
    let c2 = mk(&mut s2, Some(grid3), "C", 0, json!({"gridColumnSpan": 2}));
    let d2 = mk(&mut s2, None, "D", 420, json!({}));
    s2.execute("select.none", &json!({})).unwrap();

    let mut u2 = Ui::new(s2);
    u2.app.ui.expanded.insert(grid3);
    u2.frame(vec![]);
    assert_eq!(u2.app.session.doc().unwrap().node(grid3).unwrap().children, vec![m, a2, b2, c2]);
    assert_eq!(panel_order(&mut u2, &[m, a2, b2, c2]), vec![b2, m, a2, c2]);
    assert_eq!(grid_reading_cells(&u2, grid3), vec![(b2, 0, 0), (m, 0, 1), (a2, 1, 0), (c2, 1, 1)]);

    let (d2_pos, below_m) = (u2.row_at(d2), u2.row_at(m) + vec2(0.0, 6.0));
    u2.drag_to(d2_pos, below_m);
    u2.button(below_m, false);
    assert_eq!(u2.app.session.doc().unwrap().node(grid3).unwrap().children, vec![m, a2, b2, d2, c2]);
    assert_eq!(panel_order(&mut u2, &[m, a2, b2, d2, c2]), vec![b2, m, d2, a2, c2]);
    assert_eq!(grid_reading_cells(&u2, grid3), vec![(b2, 0, 0), (m, 0, 1), (d2, 0, 2), (a2, 1, 0), (c2, 1, 1)]);
    let doc2 = u2.app.session.doc().unwrap();
    let m_node = doc2.node(m).unwrap();
    assert!(m_node.is_mask);
    assert_eq!((m_node.child_layout.grid_column, m_node.child_layout.grid_row), (Some(1), Some(0)));
    assert_eq!(doc2.paint_runs(doc2.node(grid3).unwrap()), std::slice::from_ref(&(0..5)));
}

#[test]
fn grid_drag_preserves_original_z_order_across_floating_and_pinned_masks() {
    let rect = |s: &mut Session, parent: NodeId, name: &str, x: i32, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "x": x, "width": 60, "height": 30, "name": name, "props": props}))
            .unwrap())
    };
    // Stored [M1, A, F, H, B]: M1 is a floating visible mask below A's pinned group [A, F, H]
    // (A anchored at col 0 row 2, F auto, H absolute, B auto -> panel [M1, F, B, H, A]).
    // Dragging B below H requests [M1, F, H, B, A] and must keep M1 below A at index 0.
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridZOrderMasks", "width": 240, "height": 260, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let m1 = rect(&mut s, grid, "M1", 0, json!({"isMask": true}));
    let a = rect(&mut s, grid, "A", 80, json!({"isMask": true, "gridColumn": 0, "gridRow": 2}));
    let f = rect(&mut s, grid, "F", 160, json!({}));
    let h = rect(&mut s, grid, "H", 240, json!({"absolute": true}));
    let b = rect(&mut s, grid, "B", 320, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);
    assert_eq!(panel_order(&mut u, &[m1, a, f, h, b]), vec![m1, f, b, h, a]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.paint_runs(doc.node(grid).unwrap()), vec![0..1, 1..5]);

    let before = doc.clone();
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, below_h) = (u.row_at(b), u.row_at(h) + vec2(0.0, 6.0));
    u.drag_to(b_pos, below_h);
    u.button(below_h, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(panel_order(&mut u, &[m1, a, f, h, b]), vec![m1, f, h, b, a]);
    let doc = u.app.session.doc().unwrap();
    let frame = doc.node(grid).unwrap();
    assert_eq!(frame.children, vec![m1, a, h, b, f]);
    assert_eq!(doc.paint_runs(frame), vec![0..1, 1..5]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
}

#[test]
fn grid_drag_with_two_masks_keeps_absolute_child_under_anchored_mask() {
    let rect = |s: &mut Session, parent: NodeId, name: &str, x: i32, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "x": x, "width": 60, "height": 30, "name": name, "props": props}))
            .unwrap())
    };
    // 0d. Two visible masks with an absolute child under the anchored mask: stored [M, A, H, B]
    // (M auto mask, A anchored mask at col 0 row 1, absolute H masked by A, auto B -> panel
    // [M, B, H, A]). Dragging B below H requests [M, H, B, A] and must keep H (and B) under A.
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridTwoMasks", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let m = rect(&mut s, grid, "M", 0, json!({"isMask": true}));
    let a = rect(&mut s, grid, "A", 80, json!({"isMask": true, "gridColumn": 0, "gridRow": 1}));
    let h = rect(&mut s, grid, "H", 160, json!({"absolute": true}));
    let b = rect(&mut s, grid, "B", 240, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);
    assert_eq!(panel_order(&mut u, &[m, a, h, b]), vec![m, b, h, a]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.paint_runs(doc.node(grid).unwrap()), vec![0..1, 1..4]);

    let before = doc.clone();
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, below_h) = (u.row_at(b), u.row_at(h) + vec2(0.0, 6.0));
    u.drag_to(b_pos, below_h);
    u.button(below_h, false);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1);
    assert_eq!(panel_order(&mut u, &[m, a, h, b]), vec![m, h, b, a]);
    assert_eq!(grid_reading_cells(&u, grid), vec![(m, 0, 0), (b, 0, 1), (a, 1, 0)]);
    let doc = u.app.session.doc().unwrap();
    let frame = doc.node(grid).unwrap();
    assert_eq!(frame.children, vec![a, h, b, m]);
    assert_eq!(doc.paint_runs(frame), vec![0..3, 3..4]);

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap(), &before);
}

#[test]
fn grid_drag_refuses_impossible_mask_boundary_crossings() {
    let rect = |s: &mut Session, parent: NodeId, name: &str, x: i32, props: serde_json::Value| {
        id(s.execute("node.create", &json!({"type": "rectangle", "parent": parent, "x": x, "width": 60, "height": 30, "name": name, "props": props}))
            .unwrap())
    };
    // 0e. Impossible mask-boundary crossings refuse to commit instead of altering mask membership.
    // Case 1: dragging B below H would unmask untouched H.
    let mut s = Session::new();
    let grid = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridNoUnmask", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let m = rect(&mut s, grid, "M", 0, json!({"isMask": true, "gridColumn": 1, "gridRow": 0}));
    let h = rect(&mut s, grid, "H", 80, json!({"absolute": true}));
    let b = rect(&mut s, grid, "B", 160, json!({}));
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.insert(grid);
    u.frame(vec![]);
    assert_eq!(panel_order(&mut u, &[m, h, b]), vec![b, h, m]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.paint_runs(doc.node(grid).unwrap()), vec![0..3]);
    let before = doc.clone();
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, below_h) = (u.row_at(b), u.row_at(h) + vec2(0.0, 6.0));
    u.drag_to(b_pos, below_h);
    u.button(below_h, false);
    assert_eq!(u.app.session.doc().unwrap(), &before);
    assert_eq!(u.app.session.undo_depth().0, undo_before);

    // Case 2: dragging B below H would mask untouched unmasked U.
    let mut s2 = Session::new();
    let grid2 = id(s2
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "GridNoMask", "width": 240, "height": 220, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 3}}),
        )
        .unwrap());
    let u_node = rect(&mut s2, grid2, "U", 0, json!({"gridColumn": 0, "gridRow": 1}));
    let a = rect(&mut s2, grid2, "A", 80, json!({"isMask": true, "gridColumn": 1, "gridRow": 1}));
    let h2 = rect(&mut s2, grid2, "H", 160, json!({"absolute": true}));
    let b2 = rect(&mut s2, grid2, "B", 240, json!({}));
    s2.execute("select.none", &json!({})).unwrap();

    let mut u2 = Ui::new(s2);
    u2.app.ui.expanded.insert(grid2);
    u2.frame(vec![]);
    assert_eq!(panel_order(&mut u2, &[u_node, a, h2, b2]), vec![b2, u_node, h2, a]);
    let doc2 = u2.app.session.doc().unwrap();
    assert_eq!(doc2.paint_runs(doc2.node(grid2).unwrap()), vec![0..1, 1..4]);
    let before2 = doc2.clone();
    let undo_before2 = u2.app.session.undo_depth().0;
    let (b2_pos, below_h2) = (u2.row_at(b2), u2.row_at(h2) + vec2(0.0, 6.0));
    u2.drag_to(b2_pos, below_h2);
    u2.button(below_h2, false);
    assert_eq!(u2.app.session.doc().unwrap(), &before2);
    assert_eq!(u2.app.session.undo_depth().0, undo_before2);
}

#[test]
fn grid_reorder_within_unedited_instance_slot_succeeds_and_undoes_in_one_step() {
    let mut s = Session::new();
    let card_frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 260, "height": 180, "name": "Card"})).unwrap());
    let slot = id(s
        .execute(
            "frame.create",
            &json!({"x": 10, "y": 10, "width": 240, "height": 160, "parent": card_frame, "name": "Content", "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}),
        )
        .unwrap());
    let rect = |s: &mut Session, name: &str, props: serde_json::Value| {
        let mut p = props;
        p["name"] = json!(name);
        id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 60, "height": 30, "parent": slot, "props": p})).unwrap())
    };
    let a_main = rect(&mut s, "A", json!({"gridColumn": 1, "gridRow": 0}));
    let _b_main = rect(&mut s, "B", json!({}));
    let _c_main = rect(&mut s, "C", json!({}));
    let comp = id(s.execute("component.create", &json!({"ids": [card_frame]})).unwrap());
    s.execute("component.makeSlot", &json!({"id": slot})).unwrap();

    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 320, "y": 0})).unwrap());
    s.execute("select.none", &json!({})).unwrap();

    let slot_inst = s.doc().unwrap().node(inst).unwrap().children[0];
    let kids = s.doc().unwrap().node(slot_inst).unwrap().children.clone();
    let [a_inst, b_inst, c_inst] = [kids[0], kids[1], kids[2]];
    assert!(!figcraft_engine::components::slot_edited(s.doc().unwrap(), slot_inst));

    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([inst, slot_inst]);
    u.frame(vec![]);

    let anchors = |u: &Ui, i: NodeId| {
        let cl = &u.app.session.doc().unwrap().node(i).unwrap().child_layout;
        (cl.grid_column, cl.grid_row)
    };
    assert_eq!(panel_order(&mut u, &[a_inst, b_inst, c_inst]), vec![b_inst, a_inst, c_inst]);
    assert_eq!(grid_reading_cells(&u, slot_inst), vec![(b_inst, 0, 0), (a_inst, 0, 1), (c_inst, 1, 0)]);

    // Drop B below A: requested panel order [A, B, C] matches the existing stored child list [A, B, C],
    // so the drop must still adopt the unedited slot and clear A's anchor in one undoable step.
    let undo_before = u.app.session.undo_depth().0;
    let (b_pos, below_a) = (u.row_at(b_inst), u.row_at(a_inst) + vec2(0.0, 6.0));
    u.drag_to(b_pos, below_a);
    u.button(below_a, false);
    assert!(u.app.ui.last_error.is_none(), "expected no error, got {:?}", u.app.ui.last_error);
    assert_eq!(u.app.session.undo_depth().0, undo_before + 1, "one undo step");
    assert!(figcraft_engine::components::slot_edited(u.app.session.doc().unwrap(), slot_inst));
    assert_eq!(anchors(&u, a_inst), (None, None));
    assert_eq!(panel_order(&mut u, &[a_inst, b_inst, c_inst]), vec![a_inst, b_inst, c_inst]);
    assert_eq!(grid_reading_cells(&u, slot_inst), vec![(a_inst, 0, 0), (b_inst, 0, 1), (c_inst, 1, 0)]);

    // A single undo restores the unedited inherited slot content and A's anchor.
    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert!(!figcraft_engine::components::slot_edited(doc, slot_inst));
    assert_eq!(doc.node(a_inst).unwrap().source, Some(a_main));
    assert_eq!(anchors(&u, a_inst), (Some(1), Some(0)));
    assert_eq!(panel_order(&mut u, &[a_inst, b_inst, c_inst]), vec![b_inst, a_inst, c_inst]);
    assert_eq!(grid_reading_cells(&u, slot_inst), vec![(b_inst, 0, 0), (a_inst, 0, 1), (c_inst, 1, 0)]);
}

#[test]
fn moving_layer_between_horizontal_frames_preserves_saved_grid_anchor() {
    let mut s = Session::new();
    let horiz1 = id(s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "H1", "width": 240, "height": 180, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}),
        )
        .unwrap());
    let item = id(s
        .execute(
            "node.create",
            &json!({"type": "rectangle", "parent": horiz1, "width": 60, "height": 30, "name": "Item", "props": {"gridColumn": 1, "gridRow": 0}}),
        )
        .unwrap());
    // Switching from grid to horizontal preserves saved child anchors.
    s.execute("node.set", &json!({"id": horiz1, "props": {"layout": "horizontal"}})).unwrap();
    let horiz2 = id(s
        .execute("node.create", &json!({"type": "frame", "name": "H2", "x": 300, "width": 240, "height": 180, "props": {"layout": "horizontal"}}))
        .unwrap());
    let other = id(s.execute("node.create", &json!({"type": "rectangle", "parent": horiz2, "width": 60, "height": 30, "name": "Other"})).unwrap());
    s.execute("select.none", &json!({})).unwrap();

    let mut u = Ui::new(s);
    u.app.ui.expanded.extend([horiz1, horiz2]);
    u.frame(vec![]);

    let anchors = |u: &Ui, i: NodeId| {
        let cl = &u.app.session.doc().unwrap().node(i).unwrap().child_layout;
        (cl.grid_column, cl.grid_row)
    };
    assert_eq!(anchors(&u, item), (Some(1), Some(0)));

    let (item_pos, below_other) = (u.row_at(item), u.row_at(other) + vec2(0.0, 6.0));
    u.drag_to(item_pos, below_other);
    u.button(below_other, false);
    assert_eq!(u.app.session.doc().unwrap().node(item).unwrap().parent, Some(horiz2));
    assert_eq!(anchors(&u, item), (Some(1), Some(0)), "saved grid anchor survives non-grid move");

    // Switching the destination to grid uses the preserved anchor.
    u.app.run("node.set", json!({"id": horiz2, "props": {"layout": "grid", "gridColumns": 2, "gridRows": 2}}));
    u.frame(vec![]);
    assert_eq!(grid_reading_cells(&u, horiz2), vec![(other, 0, 0), (item, 0, 1)]);
    assert_eq!(panel_order(&mut u, &[other, item]), vec![other, item]);
}
