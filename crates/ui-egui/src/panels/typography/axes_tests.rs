//! Type settings ▸ Variable: a slider's dots are the values its axis takes in the font's named
//! instances, and a drag let go a few points short of one lands on it, as in Figma, where a weight
//! dragged to about 583 jumps to the 600 dot.

use egui::{Event, Id, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use super::axes::{instance_stops, variable_axes};
use crate::widgets::{SLIDER_STOP_PULL, pulled_to_stop};
use crate::{FigApp, NoServices};

#[test]
fn a_value_within_the_pull_of_a_stop_lands_on_it() {
    let stops = [100.0, 400.0, 600.0, 900.0];
    // 0.25 points per unit: the pull is 24 units.
    let per_unit = 0.25;
    assert_eq!(pulled_to_stop(583.0, &stops, per_unit), 600.0);
    assert_eq!(pulled_to_stop(617.0, &stops, per_unit), 600.0);
    assert_eq!(pulled_to_stop(570.0, &stops, per_unit), 570.0, "farther than the pull stays where it is");
    assert_eq!(pulled_to_stop(583.0, &[], per_unit), 583.0, "no stops, no pull");
    assert_eq!(f64::from(SLIDER_STOP_PULL) / per_unit, 24.0);
}

/// The Variable tab for a selected text layer in SF Pro (macOS's variable system font).
struct Tab {
    app: FigApp,
    ctx: egui::Context,
    time: f64,
    text: NodeId,
    face: std::sync::Arc<figcraft_text::Face>,
}

impl Tab {
    fn new() -> Option<Self> {
        if !std::path::Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
            return None;
        }
        figcraft_text::fontdb::scan_system_fonts();
        let face = figcraft_text::find_face("SF Pro", "Regular").filter(|f| f.axis("wght").is_some() && !f.instances.is_empty())?;
        let mut s = Session::new();
        let props = json!({"fontFamily": "SF Pro", "fontStyle": "Regular", "fontSize": 24});
        let text = NodeId(s.execute("text.create", &json!({"text": "Handgloves", "props": props})).unwrap()["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [text]})).unwrap();
        let mut tab = Self { app: FigApp::new(s, Box::new(NoServices)), ctx: egui::Context::default(), time: 0.0, text, face };
        crate::theme::install_fonts(&tab.ctx, false, 0);
        crate::theme::apply(&tab.ctx, crate::theme::Tokens::light());
        for _ in 0..3 {
            tab.frame(vec![]);
        }
        Some(tab)
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 600.0))), time: Some(self.time), events, ..Default::default() };
        let face = self.face.clone();
        let mut out = self.ctx.run_ui(input, |ui| {
            let doc = self.app.session.doc().unwrap().clone();
            let styles: Vec<figcraft_doc::TextStyle> = match &doc.node(self.text).unwrap().kind {
                figcraft_doc::NodeKind::Text(t) => vec![t.style.clone()],
                _ => Vec::new(),
            };
            variable_axes(&mut self.app, ui, &[self.text], &styles, &face);
        });
        out.textures_delta.clear();
    }

    fn wght(&self) -> Option<f64> {
        match &self.app.session.doc().unwrap().node(self.text).unwrap().kind {
            figcraft_doc::NodeKind::Text(t) => t.style.variations.get("wght").copied(),
            _ => None,
        }
    }

    /// Drags the weight slider's knob from where it is to the point showing `to`, and lets go.
    fn drag_weight_to(&mut self, to: f64) {
        let axis = self.face.axis("wght").cloned().unwrap();
        let rect = self.ctx.read_response(Id::unique(("ty_axis_slider", "wght"))).expect("the weight slider").rect;
        let track = rect.shrink2(vec2(8.0, 0.0));
        let x_of = |v: f64| track.min.x + ((v - axis.min) / (axis.max - axis.min)) as f32 * track.width();
        let from = Pos2::new(x_of(axis.default), rect.center().y);
        let to = Pos2::new(x_of(to), rect.center().y);
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![press(from, true)]);
        for i in 1..=4 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
        }
        self.frame(vec![press(to, false)]);
        self.frame(vec![]);
    }

    fn points_per_unit(&self) -> f64 {
        let axis = self.face.axis("wght").unwrap();
        let rect = self.ctx.read_response(Id::unique(("ty_axis_slider", "wght"))).unwrap().rect;
        f64::from(rect.width() - 16.0) / (axis.max - axis.min)
    }
}

#[test]
fn a_weight_dragged_just_short_of_a_named_instance_lands_on_it() {
    let Some(mut tab) = Tab::new() else {
        eprintln!("no variable SF Pro; skipping");
        return;
    };
    let wi = tab.face.axes.iter().position(|a| a.tag == "wght").unwrap();
    let axis = tab.face.axes[wi].clone();
    let stops = instance_stops(&tab.face, wi);
    assert!(stops.windows(2).all(|w| w[0] < w[1]), "each stop once, in order: {stops:?}");
    let Some(stop) = stops.iter().copied().find(|s| *s > axis.default + 50.0 && *s < axis.max - 50.0) else { return };
    let slider = tab.ctx.read_response(Id::unique(("ty_axis_slider", "wght"))).unwrap().rect;
    let field = tab.ctx.read_response(Id::unique(("ty_axis_field", "wght"))).map(|r| r.rect);
    assert!(field.is_none_or(|f| f.max.y <= slider.min.y), "the field sits above the slider, on the axis name's row");
    assert!(slider.width() > 200.0, "the slider runs the tab's width: {}", slider.width());
    let short = 3.0 / tab.points_per_unit();
    tab.drag_weight_to(stop - short);
    assert_eq!(tab.wght(), Some(stop), "a drag let go {short:.1} units short of the {stop} dot lands on it");
    // Far from every stop, the value is the one dragged to.
    let gap = stops.windows(2).map(|w| (w[0], w[1])).max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))).unwrap();
    let mid = ((gap.0 + gap.1) / 2.0).round();
    tab.drag_weight_to(mid);
    let got = tab.wght().unwrap();
    assert!((got - mid).abs() <= 2.0, "between dots it stays put: {got} for {mid}");
}
