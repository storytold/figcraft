//! Type settings â–¸ Variable: a slider's dots are the values its axis takes in the font's named
//! instances, and a drag let go a few points short of one lands on it, as in Figma, where a weight
//! dragged to about 583 jumps to the 600 dot.

use egui::{Event, Id, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use super::axes::{instance_stops, slider_value, variable_axes};
use crate::widgets::{self, SLIDER_STOP_PULL, pulled_to_stop};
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

#[test]
fn a_stop_is_set_as_the_font_has_it_and_other_values_stay_inside_the_axis() {
    let axis = figcraft_text::Axis { tag: "wght".into(), name: "Weight".into(), min: 100.0, default: 400.0, max: 999.6, hidden: false };
    let stops = [450.5, 999.6];
    assert_eq!(slider_value(&axis, &stops, 450.5), 450.5, "rounding would move it off its dot");
    assert_eq!(slider_value(&axis, &stops, 999.6), 999.6);
    assert_eq!(slider_value(&axis, &stops, 999.5), 999.6, "rounded up to 1000, then kept inside the axis");
    assert_eq!(slider_value(&axis, &stops, 612.4), 612.0);
}

/// A weight slider from 100 to 900 with a stop at 600, alone in a 280 point panel: the widget
/// itself, with no font, so its pull and keys run the same on every platform.
struct Slider {
    ctx: egui::Context,
    id: Id,
    time: f64,
    value: Option<f64>,
    /// Whether the last change ended its gesture (a commit, not a preview).
    done: bool,
}

impl Slider {
    const RANGE: (f64, f64) = (100.0, 900.0);
    const STOP: f64 = 600.0;

    fn new() -> Self {
        let mut s = Self { ctx: egui::Context::default(), id: Id::unique("slider"), time: 0.0, value: Some(400.0), done: false };
        s.frame(vec![]);
        s
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.frame_focused(events, false);
    }

    fn frame_focused(&mut self, events: Vec<Event>, focus: bool) {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280.0, 200.0))), time: Some(self.time), events, ..Default::default() };
        let (id, value) = (self.id, self.value);
        let mut set = None;
        let mut out = self.ctx.run_ui(input, |ui| {
            if focus {
                ui.memory_mut(|m| m.request_focus(id));
            }
            set = widgets::slider_with_stops(ui, id, Self::RANGE.0..=Self::RANGE.1, Some(400.0), &[Self::STOP], value, "Weight");
            let _ = ui.button("next");
        });
        out.textures_delta.clear();
        if let Some((Some(v), done)) = set {
            (self.value, self.done) = (Some(v), done);
        }
    }

    /// The point on the track showing `v` (the knob's centre stays 8 points inside the ends).
    fn x_of(&self, v: f64) -> f32 {
        let track = self.ctx.read_response(self.id).expect("the slider").rect.shrink2(vec2(8.0, 0.0));
        track.min.x + ((v - Self::RANGE.0) / (Self::RANGE.1 - Self::RANGE.0)) as f32 * track.width()
    }

    /// Drags the knob from 400 to `x` and lets go there.
    fn drag_to(&mut self, x: f32) {
        let y = self.ctx.read_response(self.id).unwrap().rect.center().y;
        let (from, to) = (Pos2::new(self.x_of(400.0), y), Pos2::new(x, y));
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![press(from, true)]);
        for i in 1..=4 {
            self.frame(vec![Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
        }
        self.frame(vec![press(to, false)]);
        self.frame(vec![]);
    }
}

#[test]
fn a_drag_let_go_just_short_of_a_stop_commits_the_stop() {
    let mut s = Slider::new();
    s.drag_to(s.x_of(Slider::STOP) - (SLIDER_STOP_PULL - 2.0));
    assert_eq!(s.value, Some(Slider::STOP), "a few points short of the dot lands on it");
    assert!(s.done, "letting go commits it");
    let past = s.x_of(Slider::STOP) - (SLIDER_STOP_PULL + 4.0);
    let mut s = Slider::new();
    s.drag_to(past);
    let v = s.value.unwrap();
    assert!(v < Slider::STOP && v > 400.0, "beyond the pull, the drag stays where it was let go: {v}");
}

#[test]
fn the_keys_step_a_focused_slider_and_tab_still_leaves_it() {
    let mut s = Slider::new();
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    s.frame_focused(vec![], true);
    s.frame(vec![]);
    s.frame(vec![key(egui::Key::ArrowRight)]);
    assert!(s.value.unwrap() > 400.0, "ArrowRight raises it: {:?}", s.value);
    assert!(s.ctx.memory(|m| m.has_focus(s.id)), "an arrow key keeps focus on the slider");
    let raised = s.value.unwrap();
    s.frame(vec![key(egui::Key::ArrowLeft)]);
    assert!(s.value.unwrap() < raised, "ArrowLeft lowers it");
    s.frame(vec![key(egui::Key::End)]);
    assert_eq!(s.value, Some(900.0), "End goes to the axis's end");
    s.frame(vec![key(egui::Key::ArrowRight)]);
    assert_eq!(s.value, Some(900.0), "and no further");
    s.frame(vec![key(egui::Key::Tab)]);
    s.frame(vec![]);
    assert!(!s.ctx.memory(|m| m.has_focus(s.id)), "Tab moves on: no keyboard trap");
}

/// A variable family installed on this system, with a weight axis and named instances: SF Pro on
/// macOS, Bahnschrift or Segoe UI Variable on Windows, one of the common ones on Linux and FreeBSD.
fn variable_face() -> Option<std::sync::Arc<figcraft_text::Face>> {
    figcraft_text::fontdb::scan_system_fonts();
    ["SF Pro", "Bahnschrift", "Segoe UI Variable", "Inter", "Roboto Flex", "Noto Sans", "Cantarell", "Source Sans 3", "Open Sans", "Roboto"]
        .into_iter()
        .filter_map(|fam| figcraft_text::find_face(fam, "Regular").filter(|f| f.family.eq_ignore_ascii_case(fam)))
        .find(|f| f.axis("wght").is_some_and(|a| a.max - a.min >= 200.0) && !f.instances.is_empty())
}

/// The Variable tab for a selected text layer in an installed variable font ([`variable_face`]).
struct Tab {
    app: FigApp,
    ctx: egui::Context,
    time: f64,
    text: NodeId,
    face: std::sync::Arc<figcraft_text::Face>,
}

impl Tab {
    fn new() -> Option<Self> {
        let face = variable_face()?;
        let mut s = Session::new();
        let props = json!({"fontFamily": face.family, "fontStyle": face.style, "fontSize": 24});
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
        eprintln!("no variable font with a weight axis installed; skipping");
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
