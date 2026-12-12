//! A right-to-left UI language mirrors the toolbar and the tab strip, driven through egui
//! headless: the tools run from the pill's right end and their flyouts open leftwards from their
//! button; Home and the first tab are at the strip's right, a tab's close button is at its left,
//! and dragging a tab follows the mirrored order, off the strip too. Other windows mirror with the
//! main one. An English window is as it was.

use egui::accesskit::Role;
use egui::{Event, Pos2, RawInput, Rect, ViewportId, ViewportInfo, pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// Every AccessKit node of the next frame with `role`: its label and bounds.
fn nodes(u: &mut Ui, role: Role) -> Vec<(String, Rect)> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    nodes_in(&u.frame_output(vec![]), role)
}

/// Every AccessKit node of the frame that gave `out` with `role`: its label and bounds.
fn nodes_in(out: &egui::FullOutput, role: Role) -> Vec<(String, Rect)> {
    let update = out.platform_output.accesskit_update.as_ref().expect("an AccessKit update");
    update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == role)
        .filter_map(|(_, n)| {
            let b = n.bounds()?;
            Some((n.label()?.to_string(), Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32))))
        })
        .collect()
}

/// The bounds of the node with `role` labelled `label`.
fn bounds(u: &mut Ui, role: Role, label: &str) -> Rect {
    nodes(u, role).into_iter().find(|(l, _)| l == label).map(|(_, r)| r).unwrap_or_else(|| panic!("no {label:?} on screen"))
}

fn ui_from(s: Session, mirrored: bool) -> Ui {
    let mut u = Ui::new(s);
    u.app.ui.mirrored = mirrored;
    u.frame(vec![]);
    u.frame(vec![]);
    u
}

/// A window with files A, B and C open, in that order, C shown.
fn three_files(mirrored: bool) -> Ui {
    let mut s = Session::new();
    for (k, name) in ["A", "B", "C"].into_iter().enumerate() {
        if k > 0 {
            s.execute("file.new", &json!({})).unwrap();
        }
        s.execute("file.rename", &json!({"name": name})).unwrap();
    }
    ui_from(s, mirrored)
}

fn names(u: &Ui) -> Vec<String> {
    u.app.session.docs.iter().map(|d| d.doc.name.clone()).collect()
}

/// The middle x of each of `labels`' tabs, in that order.
fn tab_xs(u: &mut Ui, labels: &[&str]) -> Vec<f32> {
    let tabs = nodes(u, Role::Tab);
    labels.iter().map(|l| tabs.iter().find(|(t, _)| t == l).unwrap_or_else(|| panic!("no tab {l:?}")).1.center().x).collect()
}

#[test]
fn the_tab_strip_runs_from_the_right_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let xs = tab_xs(&mut u, &["Home", "A", "B", "C"]);
        let reads_on = |a: f32, b: f32| if mirrored { a > b } else { a < b };
        assert!(xs.windows(2).all(|w| reads_on(w[0], w[1])), "mirrored: {mirrored}, Home, A, B, C at {xs:?}");
        let width = u.screen.x;
        if mirrored {
            assert!(xs[0] > width / 2.0 && xs[3] > width / 2.0, "the tabs start at the right: {xs:?}");
        } else {
            assert!(xs[3] < width / 2.0, "the tabs start at the left: {xs:?}");
        }
    }
}

/// Whether file `uid`'s tab closed, or is asking about its unsaved changes before it closes.
fn closing(u: &Ui, uid: u64) -> bool {
    !u.app.session.docs.iter().any(|d| d.uid == uid) || u.app.ui.close_tab == Some(crate::windows::TabClose::Ask(uid))
}

#[test]
fn a_tabs_close_button_is_on_its_left_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let uid = u.app.session.docs[1].uid;
        let body = bounds(&mut u, Role::Tab, "B");
        // The close button is past the tab's body: at its end, its left when mirrored.
        let close = pos2(if mirrored { body.min.x - 14.0 } else { body.max.x + 14.0 }, body.center().y);
        u.button(close, true);
        u.button(close, false);
        u.frame(vec![]);
        assert!(closing(&u, uid), "mirrored: {mirrored}, the click at {close:?} didn't close B");
        // The other side of B's body is its neighbour A, not B's close button.
        let mut u = three_files(mirrored);
        let uid = u.app.session.docs[1].uid;
        let body = bounds(&mut u, Role::Tab, "B");
        let other = pos2(if mirrored { body.max.x + 14.0 } else { body.min.x - 14.0 }, body.center().y);
        u.button(other, true);
        u.button(other, false);
        u.frame(vec![]);
        assert!(!closing(&u, uid), "mirrored: {mirrored}, the click at {other:?} closed B");
    }
}

#[test]
fn dragging_a_tab_follows_the_mirrored_order() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        let xs = tab_xs(&mut u, &["A", "C"]);
        let y = bounds(&mut u, Role::Tab, "A").center().y;
        // A dropped past C, further along the strip: last.
        let past = if mirrored { xs[1] - 40.0 } else { xs[1] + 40.0 };
        u.drag_to(pos2(xs[0], y), pos2(past, y));
        u.button(pos2(past, y), false);
        u.frame(vec![]);
        assert_eq!(names(&u), ["B", "C", "A"], "mirrored: {mirrored}");
        // And back before B, the strip's first file tab.
        let xs = tab_xs(&mut u, &["A", "B"]);
        let before = if mirrored { xs[1] + 40.0 } else { xs[1] - 40.0 };
        u.drag_to(pos2(xs[0], y), pos2(before, y));
        u.button(pos2(before, y), false);
        u.frame(vec![]);
        assert_eq!(names(&u), ["A", "B", "C"], "mirrored: {mirrored}");
    }
}

/// The middle x of each of the toolbar buttons `labels` (the buttons level with the Move tool).
fn tool_xs(u: &mut Ui, labels: &[&str]) -> Vec<f32> {
    let buttons = nodes(u, Role::Button);
    let row = buttons.iter().find(|(t, _)| t == "Move").expect("the Move tool").1.center().y;
    let in_pill: Vec<_> = buttons.iter().filter(|(_, r)| (r.center().y - row).abs() < 12.0).collect();
    labels.iter().map(|l| in_pill.iter().find(|(t, _)| t == l).unwrap_or_else(|| panic!("no {l:?} button")).1.center().x).collect()
}

fn design_file(mirrored: bool) -> Ui {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 200})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    ui_from(s, mirrored)
}

#[test]
fn the_toolbar_runs_from_the_right_when_mirrored() {
    for mirrored in [false, true] {
        let mut u = design_file(mirrored);
        let xs = tool_xs(&mut u, &["Move", "Move tools", "Frame", "Rectangle", "Pen", "Text", "Comment", "Actions", "Draw", "Design", "Inspect"]);
        let reads_on = |a: f32, b: f32| if mirrored { a > b } else { a < b };
        assert!(xs.windows(2).all(|w| reads_on(w[0], w[1])), "mirrored: {mirrored}, the toolbar at {xs:?}");
        // The pill stays centred under the canvas: only the order of its items flips.
        let canvas = u.app.canvas.rect;
        let middle = (xs[0] + xs[xs.len() - 1]) / 2.0;
        assert!((middle - canvas.center().x).abs() < 20.0, "mirrored: {mirrored}, {middle} vs {}", canvas.center().x);
    }
}

/// Between two open sidebars a canvas narrower than the toolbar doesn't shrink it: the pill keeps
/// its width, reaching over the sidebars, and a tool drawn over a sidebar takes the click.
#[test]
fn the_toolbar_reaches_over_the_sidebars() {
    for mirrored in [false, true] {
        let mut u = design_file(mirrored);
        u.screen = egui::vec2(800.0, 900.0);
        u.frame(vec![]);
        u.frame(vec![]);
        let (bar, canvas) = (crate::toolbar::bar_width(&u.app), u.app.canvas.rect);
        assert!(!u.app.ui.narrow && bar > canvas.width() && bar < u.screen.x, "a {bar} toolbar over a {canvas:?} canvas");
        let labels = ["Move", "Frame", "Rectangle", "Pen", "Text", "Comment", "Actions", "Draw", "Design", "Inspect"];
        let xs = tool_xs(&mut u, &labels);
        let (first, last) = (xs.iter().copied().fold(f32::MAX, f32::min), xs.iter().copied().fold(f32::MIN, f32::max));
        assert!(first < canvas.min.x && last > canvas.max.x, "mirrored: {mirrored}, tools {first}..{last} over the sidebars of {canvas:?}");
        assert!(first > 0.0 && last < u.screen.x, "mirrored: {mirrored}, inside the window: {xs:?}");
        // A tool over a sidebar, not the canvas, is picked by a click.
        let (label, x) = labels
            .iter()
            .zip(&xs)
            .find(|(l, x)| ["Frame", "Rectangle", "Pen", "Text"].contains(l) && !canvas.x_range().contains(**x))
            .expect("a tool over a sidebar");
        let at = pos2(*x, bounds(&mut u, Role::Button, label).center().y);
        u.button(at, true);
        u.button(at, false);
        u.frame(vec![]);
        assert_ne!(u.app.session.tool.tool, figcraft_engine::ToolId::Move, "mirrored: {mirrored}, the click on {label} at {at:?} picked it");
        // The sidebar's edge stops above the pill: a drag across the pill there sizes no sidebar.
        let widths = (u.app.ui.left_width, u.app.ui.right_width);
        let edge = pos2(canvas.min.x, at.y);
        u.drag_to(edge, edge + egui::vec2(40.0, 0.0));
        u.button(edge + egui::vec2(40.0, 0.0), false);
        u.frame(vec![]);
        assert_eq!((u.app.ui.left_width, u.app.ui.right_width), widths, "mirrored: {mirrored}, a drag on the pill at the edge");
    }
}

/// `s` in a window 800 wide with both sidebars open, where the toolbar reaches over the left one,
/// after `open` (a tab of the left sidebar); and what the toolbar covers.
fn sidebar_under_the_toolbar(s: Session, open: impl FnOnce(&mut crate::FigApp)) -> (Ui, Rect) {
    let mut u = Ui::new(s);
    u.screen = egui::vec2(800.0, 900.0);
    open(&mut u.app);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let bar = covered(&u);
    assert!(bar.min.x < u.app.canvas.rect.min.x - 40.0, "the toolbar {bar:?} reaches over the left sidebar");
    (u, bar)
}

/// What the toolbar covers in the frame just drawn.
fn covered(u: &Ui) -> Rect {
    crate::toolbar::covered(crate::toolbar::kind(&u.app), &u.app, &u.ctx, u.app.canvas.rect)
}

/// Version History scrolled to its end: the oldest version's More button is clear of the toolbar
/// reaching over the sidebar, and opens its menu.
#[test]
fn the_oldest_versions_menu_opens_clear_of_the_toolbar() {
    let mut s = Session::new();
    for i in 0..20 {
        s.execute("shape.rectangle", &json!({"x": i * 50, "y": 0, "width": 40, "height": 40})).unwrap();
        s.execute("file.saveVersion", &json!({"name": format!("Version {i}")})).unwrap();
    }
    let (mut u, bar) = sidebar_under_the_toolbar(s, crate::versions::open);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -10000.0),
        modifiers: Default::default(),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    };
    u.frame(vec![Event::PointerMoved(pos2(150.0, 400.0)), wheel]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let more = nodes(&mut u, Role::Button).into_iter().filter(|(l, _)| l == "More").map(|(_, r)| r).max_by(|a, b| a.min.y.total_cmp(&b.min.y));
    let more = more.expect("the versions' More buttons");
    assert!(more.max.y < bar.min.y, "the oldest version's More {more:?} is above the toolbar {bar:?}");
    u.button(more.center(), true);
    u.button(more.center(), false);
    u.frame(vec![]);
    assert!(egui::Popup::is_any_open(&u.ctx), "the oldest version's menu opened");
}

/// A local model endpoint: it lists no models, and answers a chat request with an event stream it
/// never sends anything on, so the turn runs until it is stopped. `requests` hears of each request.
/// Dropped, it stops listening, closes the streams it holds open and ends its thread.
struct SilentEndpoint {
    url: String,
    requests: std::sync::mpsc::Receiver<()>,
    addr: std::net::SocketAddr,
    done: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl SilentEndpoint {
    fn start() -> Self {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a local port");
        let addr = listener.local_addr().expect("its address");
        let (heard, requests) = std::sync::mpsc::channel();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ending = done.clone();
        let thread = std::thread::spawn(move || {
            // The streams answered stay open until the endpoint is dropped.
            let mut open = Vec::new();
            for stream in listener.incoming() {
                if ending.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                // A request that stalls can't hold up the drop's join for long.
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                let (request, _) = crate::chat_tests::read_request(&stream);
                if request.starts_with("GET") {
                    let models = r#"{"data": []}"#;
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{models}",
                        models.len()
                    );
                } else {
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
                    let _ = stream.flush();
                    let _ = heard.send(());
                    open.push(stream);
                }
            }
        });
        Self { url: format!("http://{addr}/v1"), requests, addr, done, thread: Some(thread) }
    }
}

impl Drop for SilentEndpoint {
    fn drop(&mut self) {
        self.done.store(true, std::sync::atomic::Ordering::Relaxed);
        // A connection of its own wakes the listener to see that it is done.
        let _ = std::net::TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The Agent sidebar's composer, pinned to its bottom, stays clear of the toolbar reaching over
/// the sidebar: a click on Send starts a request, and one on Stop then ends the turn.
#[test]
fn the_agent_composers_send_and_stop_take_the_click_beside_the_toolbar() {
    let endpoint = SilentEndpoint::start();
    let base = endpoint.url.clone();
    let (mut u, bar) = sidebar_under_the_toolbar(Session::new(), |app| {
        app.ui.left_tab = crate::LeftTab::Agent;
        let mut p = figcraft_agent::Provider::new("Local", figcraft_agent::ApiKind::OpenAiCompletions, &base);
        p.model = "m".into();
        p.api_key = "k".into();
        app.chat.agents.providers = vec![p];
        app.chat.draft = "Make a button".into();
    });
    let send = bounds(&mut u, Role::Button, "Send");
    assert!(bar.x_range().contains(send.center().x), "the toolbar {bar:?} reaches Send's column {send:?}");
    assert!(send.max.y < bar.min.y, "Send {send:?} is above the toolbar {bar:?}");
    u.button(send.center(), true);
    u.button(send.center(), false);
    u.frame(vec![]);
    endpoint.requests.recv_timeout(std::time::Duration::from_secs(10)).expect("the click on Send started a request");
    assert!(u.app.chat.running, "the turn runs");
    let stop = bounds(&mut u, Role::Button, "Stop");
    assert!(stop.max.y < bar.min.y, "Stop {stop:?} is above the toolbar {bar:?}");
    u.button(stop.center(), true);
    u.button(stop.center(), false);
    for _ in 0..200 {
        if !u.app.chat.running {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
        u.frame(vec![]);
    }
    assert!(!u.app.chat.running, "the click on Stop ended the turn");
    assert!(u.app.chat.entries.iter().any(|e| matches!(e, crate::chat::Entry::Note(n) if n == "Stopped.")), "the turn says it stopped");
}

/// The first frame after the window gets shorter, the sidebars already keep clear of where the
/// toolbar is now, not of where it was the frame before.
#[test]
fn a_shorter_window_keeps_the_sidebar_clear_of_the_toolbar_at_once() {
    let (mut u, before) = sidebar_under_the_toolbar(Session::new(), |app| app.ui.left_tab = crate::LeftTab::Agent);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.screen = egui::vec2(800.0, 700.0);
    let out = u.frame_output(vec![]);
    let bar = covered(&u);
    assert!(bar.max.y < before.min.y, "the toolbar {bar:?} moved up from {before:?}");
    let send = nodes_in(&out, Role::Button).into_iter().find(|(l, _)| l == "Send").map(|(_, r)| r).expect("Send on screen");
    assert!(send.max.y < bar.min.y, "in the first frame, Send {send:?} is above the toolbar {bar:?}");
}

/// Leaving vector edit swaps its narrower pill for the main toolbar, which reaches over the
/// sidebar: by command, or by a double-click on the empty canvas, which the canvas takes in the
/// middle of a frame. In every frame the sidebar keeps clear of the pill drawn in it.
#[test]
fn leaving_vector_edit_keeps_the_sidebar_clear_of_the_wider_toolbar_at_once() {
    for by_double_click in [false, true] {
        let mut s = Session::new();
        let shape = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap()["id"].clone();
        s.execute("select.set", &json!({"ids": [shape]})).unwrap();
        let mut u = Ui::new(s);
        u.screen = egui::vec2(960.0, 900.0);
        u.app.ui.left_tab = crate::LeftTab::Agent;
        u.app.run("vector.edit.begin", json!({"id": shape}));
        u.ctx.enable_accesskit();
        for _ in 0..3 {
            u.frame(vec![]);
        }
        // The pill drawn and Send: the toolbar's node takes the pill's bounds.
        let drawn = |out: &egui::FullOutput| {
            let pill = nodes_in(out, Role::Toolbar).into_iter().find(|(l, _)| l == "Tools").map(|(_, r)| r).expect("the toolbar");
            let send = nodes_in(out, Role::Button).into_iter().find(|(l, _)| l == "Send").map(|(_, r)| r).expect("Send on screen");
            assert!(
                !pill.x_range().contains(send.center().x) || send.max.y < pill.min.y,
                "double-click: {by_double_click}, Send {send:?} is above the toolbar {pill:?} reaching its column"
            );
            pill
        };
        let canvas = u.app.canvas.rect;
        let editing = drawn(&u.frame_output(vec![]));
        assert!(canvas.x_range().contains(editing.min.x), "the vector edit pill {editing:?} fits the canvas {canvas:?}");
        let mut outs = Vec::new();
        if by_double_click {
            // Empty canvas, well clear of the shape.
            let shape = Rect::from_two_pos(u.app.to_screen(0.0, 0.0), u.app.to_screen(100.0, 100.0));
            let p = pos2(canvas.max.x - 40.0, canvas.min.y + 120.0);
            assert!(!shape.expand(40.0).contains(p), "{p:?} is off the shape at {shape:?}");
            u.frame(vec![Event::PointerMoved(p)]);
            for _ in 0..2 {
                for pressed in [true, false] {
                    let press = Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
                    outs.push(u.frame_output(vec![press]));
                }
            }
        } else {
            u.app.run("vector.edit.end", json!({}));
        }
        outs.push(u.frame_output(vec![]));
        for out in &outs {
            drawn(out);
        }
        assert!(u.app.session.ds().unwrap().vector_edit.is_none(), "double-click: {by_double_click}, vector edit ended");
        let bar = drawn(&outs[outs.len() - 1]);
        assert!(
            bar.width() > editing.width() && bar.min.x < canvas.min.x,
            "double-click: {by_double_click}, the main toolbar {bar:?} reaches over the sidebar"
        );
    }
}

/// The Move tool's middle x after a trackpad scroll of `delta` over it, on a canvas too narrow
/// for the toolbar.
fn move_tool_after_scroll(mirrored: bool, delta: egui::Vec2) -> (f32, f32) {
    let mut u = design_file(mirrored);
    u.screen = egui::vec2(420.0, 900.0);
    u.frame(vec![]);
    u.frame(vec![]);
    let (bar, canvas) = (crate::toolbar::bar_width(&u.app), u.app.canvas.rect);
    assert!(bar > canvas.width(), "the toolbar ({bar}) overflows the canvas {canvas:?}");
    let before = bounds(&mut u, Role::Button, "Move").center();
    let source = egui::MouseWheelSource::Trackpad;
    let scroll = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, source, delta, phase: egui::TouchPhase::Move, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(before), scroll]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    (before.x, bounds(&mut u, Role::Button, "Move").center().x)
}

/// A sideways swipe slides a narrow toolbar as a drag would: the tools follow the fingers, and the
/// later ones come in from the strip's end, the left when mirrored. The wheel's down brings them
/// in either way.
#[test]
fn a_narrow_toolbar_scrolls_toward_its_end() {
    for mirrored in [false, true] {
        // Toward the toolbar's end: leftwards, mirrored rightwards.
        let ahead = if mirrored { 1.0 } else { -1.0 };
        let (before, after) = move_tool_after_scroll(mirrored, egui::vec2(60.0 * ahead, 0.0));
        assert!((after - before) * ahead > 10.0, "mirrored: {mirrored}, a swipe: Move from {before} to {after}");
        // The other way, the toolbar is already at its start.
        let (before, after) = move_tool_after_scroll(mirrored, egui::vec2(-60.0 * ahead, 0.0));
        assert!((after - before).abs() < 0.5, "mirrored: {mirrored}, a swipe back: Move from {before} to {after}");
        let (before, after) = move_tool_after_scroll(mirrored, egui::vec2(0.0, -60.0));
        assert!((after - before) * ahead > 10.0, "mirrored: {mirrored}, the wheel: Move from {before} to {after}");
    }
}

#[test]
fn a_tool_flyout_opens_on_the_mirrored_side() {
    for mirrored in [false, true] {
        let mut u = design_file(mirrored);
        let button = bounds(&mut u, Role::Button, "Rectangle");
        u.app.ui.tool_flyout = Some("shape");
        u.frame(vec![]);
        let items = nodes(&mut u, Role::MenuItemCheckBox);
        let item = items.iter().find(|(l, _)| l == "Ellipse").map(|(_, r)| *r).expect("the Shape tools flyout");
        assert!(item.max.y < button.min.y, "the flyout is above the pill");
        if mirrored {
            assert!((item.max.x - (button.max.x - 8.0)).abs() < 0.5, "its right edge on the button's, opening leftwards: {item:?} {button:?}");
        } else {
            assert!((item.min.x - (button.min.x + 8.0)).abs() < 0.5, "its left edge on the button's, opening rightwards: {item:?} {button:?}");
        }
    }
}

/// A window on the screen: its inside, and its outside with the title bar and borders the system
/// draws around it.
#[derive(Clone, Copy)]
struct Window {
    inner: Rect,
    outer: Rect,
}

/// One frame of `events` in `window`.
fn frame_in(u: &mut Ui, window: Window, events: Vec<Event>) {
    let mut raw = RawInput { events, ..Default::default() };
    let info = ViewportInfo { inner_rect: Some(window.inner), outer_rect: Some(window.outer), ..Default::default() };
    raw.viewports.insert(ViewportId::ROOT, info);
    u.frame_raw(raw);
}

fn press(u: &mut Ui, window: Window, p: Pos2, pressed: bool) {
    let button = Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame_in(u, window, vec![Event::PointerMoved(p), button]);
}

#[test]
fn a_tab_dragged_off_the_strip_is_held_by_its_new_windows_tab() {
    for title_bar in [crate::TitleBar::Native, crate::TitleBar::Custom] {
        for mirrored in [false, true] {
            let case = format!("{title_bar:?}, mirrored: {mirrored}");
            let mut u = three_files(mirrored);
            u.app.ui.title_bar = title_bar;
            let inner = Rect::from_min_size(pos2(200.0, 100.0), u.screen);
            // The system's title bar and borders around a window with one; none without.
            let outer = if title_bar == crate::TitleBar::Native {
                Rect::from_min_max(inner.min - egui::vec2(8.0, 31.0), inner.max + egui::vec2(8.0, 8.0))
            } else {
                inner
            };
            let window = Window { inner, outer };
            frame_in(&mut u, window, vec![]);
            // The first file tab: where the new window's one tab will be, as that window has this
            // one's width, window buttons and Home.
            let first = bounds(&mut u, Role::Tab, "A");
            if title_bar == crate::TitleBar::Custom && mirrored {
                // The window buttons stay at the right, at the strip's start: Home and the first
                // tab come after them (three buttons, over 100 points).
                let home = bounds(&mut u, Role::Tab, "Home");
                assert!(home.max.x < u.screen.x - 100.0, "{case}: Home at {home:?} clears the window buttons");
            }
            let from = bounds(&mut u, Role::Tab, "B").center();
            let to = from + egui::vec2(-150.0, 300.0);
            // Measured, the drag runs as in the desktop app: other windows are windows of their
            // own.
            u.ctx = crate::framework::headless_context();
            u.ctx.set_embed_viewports(false);
            frame_in(&mut u, window, vec![]);
            frame_in(&mut u, window, vec![]);
            press(&mut u, window, from, true);
            for k in 1..=10 {
                frame_in(&mut u, window, vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
            }
            press(&mut u, window, to, false);
            frame_in(&mut u, window, vec![]);
            let [w] = &u.app.windows.list[..] else { panic!("{case}: no new window") };
            // The new window's outer corner, then its inside, past the same title bar and borders.
            let at = w.geo.pos.expect("the new window's place");
            let inside = at + (inner.min - outer.min);
            // Where the pointer is inside the new window: on its file tab, not on its window
            // buttons, Home or the title bar.
            let held = inner.min + to.to_vec2() - inside.to_vec2();
            assert!(first.contains(held), "{case}: held at {held:?}, the tab is at {first:?}");
        }
    }
}

#[test]
fn other_windows_mirror_with_the_main_one() {
    for mirrored in [false, true] {
        let mut u = three_files(mirrored);
        u.ctx.set_embed_viewports(false);
        let id = crate::control::handle(&mut u.app, &u.ctx, "window.new", &json!({"index": 0})).unwrap()["window"].as_u64().unwrap();
        u.frame(vec![]);
        // A new window reads the language the app shows, and its own setup keeps it.
        let ctx = u.ctx.clone();
        let child = crate::windows::as_window(&mut u.app, id, |app| {
            app.viewport_setup(&ctx);
            app.ui.mirrored
        });
        assert_eq!(child, Some(mirrored), "a new window");
        // A change of language made while the other window draws reaches the main one, and back.
        crate::windows::as_window(&mut u.app, id, |app| app.ui.mirrored = !mirrored);
        assert_eq!(u.app.ui.mirrored, !mirrored, "the main window");
        u.app.ui.mirrored = mirrored;
        assert_eq!(crate::windows::as_window(&mut u.app, id, |app| app.ui.mirrored), Some(mirrored), "the other window");
    }
}
