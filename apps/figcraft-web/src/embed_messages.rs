//! The read-only prototype iframe's navigation channel to its immediate parent.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Next,
    Back,
    Restart,
}

impl Command {
    fn from_message(kind: &str) -> Option<Self> {
        match kind {
            "figcraft:prototype-next" => Some(Self::Next),
            "figcraft:prototype-back" => Some(Self::Back),
            "figcraft:prototype-restart" => Some(Self::Restart),
            _ => None,
        }
    }

    fn apply(self, player: &mut figcraft_ui_egui::present::Presenter, now: f64) {
        match self {
            Self::Next => {
                player.step_frame(true, now);
            }
            Self::Back => player.back(now),
            Self::Restart => player.restart(player.start(), now),
        }
    }
}

fn from_parent(is_parent: bool, sender: &str, parent_origin: &str) -> bool {
    is_parent && sender == parent_origin
}

fn frame_change(last: &mut Option<u64>, player: Option<&figcraft_ui_egui::present::Presenter>) -> Option<u64> {
    let shown = player.and_then(|p| p.shown_frame()).map(|id| id.0);
    if *last == shown {
        return None;
    }
    *last = shown;
    shown
}

#[cfg(target_arch = "wasm32")]
pub use browser::Bridge;

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::{Command, from_parent};
    use std::{cell::RefCell, collections::VecDeque, rc::Rc};

    use figcraft_ui_egui::present::Presenter;
    use wasm_bindgen::{JsCast, closure::Closure};
    use web_sys::{MessageEvent, Window};

    pub struct Bridge {
        window: Window,
        parent: Window,
        origin: String,
        listener: Closure<dyn Fn(MessageEvent)>,
        commands: Rc<RefCell<VecDeque<Command>>>,
        last_frame: Option<u64>,
    }

    impl Bridge {
        pub fn connect(ctx: egui::Context) -> Option<Self> {
            let window = web_sys::window()?;
            let parent = window.parent().ok()??;
            if js_sys::Object::is(&parent, &window) {
                return None;
            }
            let referrer = web_sys::Url::new(&window.document()?.referrer()).ok()?;
            if !matches!(referrer.protocol().as_str(), "https:" | "http:") {
                return None;
            }
            let origin = referrer.origin();
            let commands = Rc::new(RefCell::new(VecDeque::new()));
            let (source, allowed, inbox) = (parent.clone(), origin.clone(), commands.clone());
            let listener = Closure::<dyn Fn(MessageEvent)>::new(move |event: MessageEvent| {
                let is_parent = event.source().is_some_and(|s| js_sys::Object::is(&s, &source));
                if !from_parent(is_parent, &event.origin(), &allowed) {
                    return;
                }
                let Ok(kind) = js_sys::Reflect::get(&event.data(), &"type".into()) else { return };
                let Some(command) = kind.as_string().as_deref().and_then(Command::from_message) else { return };
                let mut commands = inbox.borrow_mut();
                if commands.len() < 64 {
                    commands.push_back(command);
                    ctx.request_repaint();
                }
            });
            window.add_event_listener_with_callback("message", listener.as_ref().unchecked_ref()).ok()?;
            Some(Self { window, parent, origin, listener, commands, last_frame: None })
        }

        /// Apply one command per draw so the host can observe each shown frame.
        pub fn navigate(&self, player: Option<&mut Presenter>, ctx: &egui::Context) {
            let mut commands = self.commands.borrow_mut();
            let Some(player) = player else {
                commands.clear();
                return;
            };
            let Some(command) = commands.pop_front() else { return };
            let now = ctx.input(|i| i.time);
            command.apply(player, now);
            if !commands.is_empty() {
                ctx.request_repaint();
            }
        }

        pub fn shown(&mut self, player: Option<&Presenter>) {
            if let Some(id) = super::frame_change(&mut self.last_frame, player) {
                let message = js_sys::Object::new();
                if js_sys::Reflect::set(&message, &"type".into(), &"figcraft:prototype-frame-change".into()).is_ok()
                    && js_sys::Reflect::set(&message, &"frameId".into(), &id.to_string().into()).is_ok()
                {
                    let _ = self.parent.post_message(&message, &self.origin);
                }
            }
        }
    }

    impl Drop for Bridge {
        fn drop(&mut self) {
            let _ = self.window.remove_event_listener_with_callback("message", self.listener.as_ref().unchecked_ref());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use egui::{Event, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
    use figcraft_ui_egui::{FigApp, NoServices};
    use serde_json::json;

    fn draw_player(ctx: &egui::Context, app: &mut FigApp, events: Vec<Event>) -> egui::FullOutput {
        let input = RawInput { events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0))), ..Default::default() };
        app.before_input(ctx);
        let mut output = ctx.run_ui(input, |ui| app.ui(ui));
        output.textures_delta.clear();
        output
    }

    #[test]
    fn navigation_buttons_announce_the_destination_on_its_draw() {
        let ctx = figcraft_ui_egui::framework::headless_context();
        ctx.enable_accesskit();
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(NoServices));
        let [a, b] = [0, 300].map(|x| app.run("frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap());
        app.run("proto.present", json!({"start": a})).unwrap();
        let mut last = None;
        assert_eq!(frame_change(&mut last, app.ui.present.as_ref()), None, "nothing drawn yet");
        let mut draw = |events| {
            let output = draw_player(&ctx, &mut app, events);
            let player = app.ui.present.as_ref().unwrap();
            (frame_change(&mut last, Some(player)), player.current.0, output)
        };
        assert_eq!(draw(vec![]).0, Some(a));
        for (label, from, to) in [("Next frame", a, b), ("Previous frame", b, a)] {
            let tree = draw(vec![]).2.platform_output.accesskit_update.unwrap();
            let bounds = tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).unwrap().1.bounds().unwrap();
            let pos = pos2((bounds.x0 + bounds.x1) as f32 / 2.0, (bounds.y0 + bounds.y1) as f32 / 2.0);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            draw(vec![Event::PointerMoved(pos), button(true)]);
            let (event, destination, _) = draw(vec![button(false)]);
            assert_eq!(destination, to, "{label} selected its destination");
            assert_eq!(event, None, "the click pass still drew frame {from}");
            assert_eq!(draw(vec![]).0, Some(to), "the destination is now on screen");
            assert_eq!(draw(vec![]).0, None, "an unchanged draw is silent");
        }
    }

    #[test]
    fn host_next_after_dissolve_event_leaves_a_visible_destination() {
        let ctx = figcraft_ui_egui::framework::headless_context();
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(NoServices));
        let [a, b, c] =
            [0, 300, 600].map(|x| app.run("frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200})).unwrap()["id"].as_u64().unwrap());
        let hot = app.run("shape.rectangle", json!({"parent": a, "x": 40, "y": 40, "width": 120, "height": 120})).unwrap()["id"].clone();
        app.run("proto.interaction.add", json!({"id": hot, "dest": b, "transition": {"type": "dissolve"}, "durationMs": 500, "easing": "linear"}))
            .unwrap();
        app.run("proto.present", json!({"start": a})).unwrap();
        let mut last = None;
        draw_player(&ctx, &mut app, vec![]);
        assert_eq!(frame_change(&mut last, app.ui.present.as_ref()), Some(a));
        let hotspot = &app.inspect()["presenter"]["hotspots"][0]["rect"];
        let position = |axis: usize| hotspot[axis].as_f64().unwrap() as f32;
        let pos = pos2((position(0) + position(2)) / 2.0, (position(1) + position(3)) / 2.0);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        draw_player(&ctx, &mut app, vec![Event::PointerMoved(pos), button(true)]);
        let click = draw_player(&ctx, &mut app, vec![button(false)]);
        let name = format!("present-{b}");
        let texture = ctx.tex_manager().read().allocated().find(|(_, meta)| meta.name == name).map(|(id, _)| *id).unwrap();
        let visible = |output: egui::FullOutput| {
            ctx.tessellate(output.shapes, output.pixels_per_point).iter().any(
                |p| matches!(&p.primitive, egui::epaint::Primitive::Mesh(m) if m.texture_id == texture && m.vertices.iter().any(|v| v.color.a() > 0)),
            )
        };
        assert_eq!(app.ui.present.as_ref().unwrap().current.0, b);
        assert!(!visible(click), "B is transparent on the click pass");
        assert_eq!(frame_change(&mut last, app.ui.present.as_ref()), None);

        let next_draw = draw_player(&ctx, &mut app, vec![]);
        assert!(visible(next_draw), "B contributes to the dissolve before the host can advance");
        assert_eq!(frame_change(&mut last, app.ui.present.as_ref()), Some(b));
        Command::from_message("figcraft:prototype-next").unwrap().apply(app.ui.present.as_mut().unwrap(), ctx.input(|i| i.time));
        draw_player(&ctx, &mut app, vec![]);
        assert_eq!(frame_change(&mut last, app.ui.present.as_ref()), Some(c));
    }

    #[test]
    fn only_the_parent_at_its_original_origin_can_navigate() {
        let host = "https://host.example";
        assert!(from_parent(true, host, host));
        assert!(!from_parent(false, host, host));
        for other in ["https://host.example:8443", "http://host.example", "null"] {
            assert!(!from_parent(true, other, host));
        }
    }

    #[test]
    fn only_playback_commands_are_recognized() {
        for (kind, expected) in [
            ("figcraft:prototype-next", Some(Command::Next)),
            ("figcraft:prototype-back", Some(Command::Back)),
            ("figcraft:prototype-restart", Some(Command::Restart)),
            ("figcraft:prototype-frame-change", None),
            ("figcraft:open", None),
            ("", None),
        ] {
            assert_eq!(Command::from_message(kind), expected);
        }
    }
}
