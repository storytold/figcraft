//! An Alt-drag of a main component drops a linked instance when Alt is still held as the button
//! goes up, even when Alt is let go later in the same frame: the release's own keys decide.

use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::{FigApp, NoServices};

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

struct Canvas {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
}

impl Canvas {
    fn frame(&mut self, events: Vec<Event>, modifiers: Modifiers) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(self.time),
            modifiers,
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
    }
}

#[test]
fn alt_released_in_the_same_frame_as_the_button_still_drops_an_instance() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let main = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let mut c = Canvas { ctx: crate::framework::headless_context(), app: FigApp::new(s, Box::new(NoServices)), time: 0.0 };
    for _ in 0..3 {
        c.frame(vec![], Modifiers::NONE);
    }
    let (from, to) = (c.app.to_screen(50.0, 50.0), c.app.to_screen(250.0, 50.0));
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
    c.frame(vec![Event::PointerMoved(from), button(from, true)], Modifiers::ALT);
    for i in 1..=10 {
        c.frame(vec![Event::PointerMoved(from + (to - from) * i as f32 / 10.0)], Modifiers::ALT);
    }
    // The button goes up with Alt held, and Alt goes up before the frame is read.
    c.frame(vec![button(to, false), Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);

    let doc = c.app.session.doc().unwrap();
    assert_eq!(doc.world_bounds(main).unwrap().x0, 0.0, "the main stays where it was");
    let [copy] = c.app.session.selection()[..] else { panic!("one layer dropped") };
    assert!(matches!(doc.node(copy).unwrap().kind, NodeKind::Instance { component, .. } if component == main));
    assert!(doc.world_bounds(copy).unwrap().x0 > 100.0, "the instance is at the drop");
}
