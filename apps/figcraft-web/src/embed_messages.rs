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
}

fn from_parent(is_parent: bool, sender: &str, parent_origin: &str) -> bool {
    is_parent && sender == parent_origin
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
            match command {
                Command::Next => {
                    player.step_frame(true, now);
                }
                Command::Back => player.back(now),
                Command::Restart => player.restart(player.start(), now),
            }
            if !commands.is_empty() {
                ctx.request_repaint();
            }
        }

        pub fn shown(&mut self, player: Option<&Presenter>) {
            let frame = player.map(|p| p.current.0);
            if frame == self.last_frame {
                return;
            }
            self.last_frame = frame;
            if let Some(id) = frame {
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
