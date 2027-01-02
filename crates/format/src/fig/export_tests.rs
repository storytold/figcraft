//! `.fig` export tests: generated documents round trip through our own importer (layer tree,
//! geometry within tolerance, paints, text, auto layout, components, prototypes); the written file
//! decodes with the generic decoder and lists every layer after its parent; the encoder agrees
//! with the decoder; junk documents never panic.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::color::{BlendMode, Color, ColorStop, Gradient, GradientKind, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::geom::{Affine, Point};
use figcraft_doc::proto::{
    Action, Direction, Easing, Flow, Interaction, KeyMods, Overflow, OverlayAnchor, OverlayPosition, ScrollPosition, Transition, Trigger,
};
use figcraft_doc::*;
use serde_json::Value;

use super::kiwi::{Kind, Kv, Schema, Type, encode};
use super::*;

/// Variables, shared styles and instance sizes (uses this module's generators and comparisons).
#[path = "assets_tests.rs"]
mod assets;

/// A cheap deterministic generator.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
    /// A value in `lo..hi` in steps of 1/8 (exact in 32-bit floats).
    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        let steps = ((hi - lo) * 8.0).max(1.0) as u64;
        lo + self.below(steps) as f64 / 8.0
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

fn rgb(r: &mut Lcg) -> Color {
    Color::new(r.below(9) as f32 / 8.0, r.below(9) as f32 / 8.0, r.below(9) as f32 / 8.0, 1.0)
}

const BLENDS: [BlendMode; 4] = [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay];

fn paint(r: &mut Lcg, image: &str) -> Paint {
    let kind = match r.below(4) {
        0 | 1 => PaintKind::Solid { color: rgb(r) },
        2 => {
            let kind = r.pick(&[GradientKind::Linear, GradientKind::Radial, GradientKind::Angular, GradientKind::Diamond]);
            let mut g = Gradient::default_for(kind, rgb(r));
            g.from = (r.f(0.0, 1.0), r.f(0.0, 1.0));
            g.to = (g.from.0 + r.f(0.25, 1.0), g.from.1 - r.f(0.0, 0.5));
            // Across the main axis (handles on one line can't be written).
            let k = r.pick(&[0.5, 1.0]);
            g.width = (g.from.0 - (g.to.1 - g.from.1) * k, g.from.1 + (g.to.0 - g.from.0) * k);
            g.stops = vec![ColorStop { position: 0.0, color: rgb(r) }, ColorStop { position: 0.5, color: rgb(r).with_alpha(0.5) }];
            PaintKind::Gradient(g)
        }
        _ => {
            let mut p =
                Paint::image(image.to_string(), r.pick(&[ImageScaleMode::Fill, ImageScaleMode::Fit, ImageScaleMode::Tile, ImageScaleMode::Crop]));
            if let PaintKind::Image(img) = &mut p.kind {
                img.rotation = r.below(4) as i32;
                img.scale = r.f(0.5, 2.0);
                if img.scale_mode == ImageScaleMode::Crop {
                    img.crop = Some([r.f(0.5, 1.0), 0.0, 0.0, r.f(0.5, 1.0), r.f(0.0, 0.25), r.f(0.0, 0.25)]);
                }
            }
            p.kind
        }
    };
    Paint { kind, opacity: r.pick(&[1.0, 0.5, 0.25]), visible: r.chance(85), blend: r.pick(&BLENDS), color_alpha: 1.0, show_in_export: true }
}

fn effect(r: &mut Lcg) -> Effect {
    let shadow = |r: &mut Lcg| Shadow {
        color: rgb(r).with_alpha(0.25),
        offset: (r.f(-4.0, 4.0), r.f(-4.0, 4.0)),
        radius: r.f(0.0, 8.0),
        spread: r.f(-2.0, 2.0),
        blend: r.pick(&BLENDS),
        show_behind: r.chance(30),
    };
    let blur = |r: &mut Lcg| {
        let mut b = Blur { radius: r.f(1.0, 10.0), ..Blur::default() };
        if r.chance(40) {
            b.blur_type = BlurType::Progressive;
            b.start_radius = r.f(0.0, 2.0);
            b.start = (0.5, 0.0);
            b.end = (0.5, 1.0);
        }
        b
    };
    let kind = match r.below(6) {
        0 => EffectKind::DropShadow(shadow(r)),
        1 => EffectKind::InnerShadow(shadow(r)),
        2 => EffectKind::LayerBlur(blur(r)),
        3 => EffectKind::BackgroundBlur(blur(r)),
        4 => EffectKind::Noise(Noise {
            mode: r.pick(&[NoiseMode::Mono, NoiseMode::Duo, NoiseMode::Multi]),
            size: r.f(0.5, 4.0),
            size_y: r.chance(50).then_some(2.5),
            density: r.f(0.0, 1.0),
            color: rgb(r),
            secondary: rgb(r),
            opacity: 0.5,
            blend: BlendMode::Normal,
            anchor: None,
        }),
        _ => EffectKind::Texture(Texture { size: r.f(1.0, 4.0), size_y: None, radius: r.f(0.0, 4.0), clip_to_shape: r.chance(50), anchor: None }),
    };
    Effect { kind, visible: r.chance(90) }
}

/// Random looks: paints, strokes, effects, opacity, blend, corners, constraints, a rotation.
fn style(r: &mut Lcg, n: &mut Node, image: &str) {
    n.fills = (0..r.below(3)).map(|_| paint(r, image)).collect();
    n.strokes = (0..r.below(2)).map(|_| Paint::solid(rgb(r))).collect();
    n.stroke.weight = r.f(0.0, 4.0);
    n.stroke.align = r.pick(&[StrokeAlign::Inside, StrokeAlign::Center, StrokeAlign::Outside]);
    n.stroke.join = r.pick(&[StrokeJoin::Miter, StrokeJoin::Bevel, StrokeJoin::Round]);
    let cap = r.pick(&[StrokeCap::None, StrokeCap::Round, StrokeCap::Square]);
    (n.stroke.cap_start, n.stroke.cap_end) = (cap, cap);
    n.stroke.miter_limit = r.pick(&[4.0, 2.0, 10.0]);
    if r.chance(20) {
        n.stroke.dashes = vec![r.f(1.0, 6.0), r.f(1.0, 6.0)];
    }
    if r.chance(15) && matches!(n.kind, NodeKind::Rectangle | NodeKind::Frame) {
        n.stroke.sides = Some([1.0, 2.0, 0.0, 3.0]);
    }
    n.effects = (0..r.below(3)).map(|_| effect(r)).collect();
    n.opacity = r.pick(&[1.0, 0.75, 0.5]);
    n.visible = r.chance(90);
    n.locked = r.chance(10);
    if !n.kind.is_container() {
        n.blend = r.pick(&BLENDS);
    }
    if n.kind.has_corner_radius() {
        n.corners.radii = if n.kind.has_independent_corners() && r.chance(40) { [1.0, 2.0, 3.0, 4.0] } else { [r.f(0.0, 8.0); 4] };
        n.corners.smoothing = r.pick(&[0.0, 0.6]);
    }
    n.constraints = Constraints {
        horizontal: r.pick(&[HConstraint::Left, HConstraint::Right, HConstraint::LeftRight, HConstraint::Center, HConstraint::Scale]),
        vertical: r.pick(&[VConstraint::Top, VConstraint::Bottom, VConstraint::TopBottom, VConstraint::Center, VConstraint::Scale]),
    };
    if r.chance(30) {
        let a = r.f(-1.5, 1.5);
        n.transform *= Affine::rotate(a);
    }
    if r.chance(15) {
        n.exports =
            vec![ExportSetting { size: ExportSize::Scale { value: 2.0 }, suffix: "@2x".into(), format: ExportFormat::Png, ..Default::default() }];
    }
}

fn text_data(r: &mut Lcg) -> TextData {
    const BITS: [&str; 8] = ["Hello", " ", "wörld", "😀", "\n", "日本", "x", "Fig"];
    let chars: String = (0..1 + r.below(8)).map(|_| r.pick(&BITS)).collect();
    let mut td = TextData::new(chars);
    td.style.font_size = r.f(8.0, 32.0);
    td.style.font_style = r.pick(&["Regular", "Bold"]).into();
    td.style.letter_spacing = r.pick(&[LetterSpacing::Percent(0.0), LetterSpacing::Percent(5.0), LetterSpacing::Pixels(1.5)]);
    td.style.line_height = r.pick(&[LineHeight::Auto, LineHeight::Pixels(20.0), LineHeight::Percent(150.0), LineHeight::Percent(100.0)]);
    td.style.case = r.pick(&[TextCase::Original, TextCase::Upper, TextCase::Title]);
    td.style.decoration = r.pick(&[TextDecoration::None, TextDecoration::Underline, TextDecoration::Strikethrough]);
    if r.chance(15) {
        td.style.link = Some("https://example.com/a".into());
    }
    if r.chance(15) {
        td.style.fills = Some(vec![Paint::solid(rgb(r))]);
    }
    td.auto_resize = r.pick(&[TextAutoResize::WidthAndHeight, TextAutoResize::Height, TextAutoResize::None, TextAutoResize::Truncate]);
    if td.auto_resize == TextAutoResize::Truncate {
        td.max_lines = 2;
    }
    td.align_h = r.pick(&[TextAlignH::Left, TextAlignH::Center, TextAlignH::Right, TextAlignH::Justified]);
    td.align_v = r.pick(&[TextAlignV::Top, TextAlignV::Middle, TextAlignV::Bottom]);
    td.paragraph_spacing = r.f(0.0, 8.0);
    let n = td.char_count();
    for _ in 0..r.below(3) {
        let (a, b) = (r.below(n as u64 + 1) as usize, r.below(n as u64 + 1) as usize);
        let (size, bold, fill, ls) = (r.f(8.0, 40.0), r.chance(50), r.chance(30).then(|| vec![Paint::solid(rgb(r))]), r.f(0.0, 10.0));
        td.restyle(a.min(b), a.max(b), |s| {
            s.font_size = size;
            if bold {
                s.font_style = "Bold".into();
            }
            if fill.is_some() {
                s.fills = fill.clone();
            }
            s.letter_spacing = LetterSpacing::Percent(ls);
            s.decoration = TextDecoration::Underline;
        });
    }
    if r.chance(30) {
        let list = r.pick(&[ListStyle::Bulleted, ListStyle::Numbered]);
        td.set_para_lists(0, 1, |p| p.list = list);
    }
    td
}

fn network(r: &mut Lcg, w: f64, h: f64) -> VectorNetwork {
    let pts: Vec<Point> = (0..3 + r.below(4)).map(|_| Point::new(r.f(0.0, w), r.f(0.0, h))).collect();
    let mut net = VectorNetwork::from_points(&pts, r.chance(60));
    if let Some(s) = net.segments.first_mut() {
        s.ta = (r.f(0.0, 8.0), 0.0);
        s.tb = (0.0, r.f(-8.0, 0.0));
    }
    if let Some(v) = net.vertices.get_mut(1) {
        v.radius = r.pick(&[0.0, 2.0]);
        v.mirror = r.pick(&[None, Some(HandleMirroring::Angle), Some(HandleMirroring::AngleAndLength), Some(HandleMirroring::None)]);
    }
    if let Some(reg) = net.regions.first_mut() {
        reg.winding = r.pick(&[WindingRule::NonZero, WindingRule::EvenOdd]);
    }
    net
}

struct Gen {
    r: Lcg,
    doc: Document,
    image: String,
    /// Top-level frames (prototype destinations) and every layer made.
    frames: Vec<NodeId>,
    layers: Vec<NodeId>,
}

impl Gen {
    fn node(&mut self, parent: NodeId, kind: NodeKind, name: &str) -> NodeId {
        let (x, y, w, h) = (self.r.f(-50.0, 400.0), self.r.f(-50.0, 400.0), self.r.f(1.0, 200.0), self.r.f(1.0, 120.0));
        let id = self.doc.create(parent, kind, name, x, y, w, h).unwrap();
        let image = self.image.clone();
        let n = self.doc.node_mut(id).unwrap();
        style(&mut self.r, n, &image);
        self.layers.push(id);
        id
    }

    /// A random layer under `parent` (with children for containers), `depth` levels down.
    fn layer(&mut self, parent: NodeId, depth: usize) -> NodeId {
        let parent_layout = self.doc.node(parent).and_then(|p| p.layout.clone());
        let on_page = self.doc.node(parent).is_some_and(Node::is_page);
        let kind = if depth >= 3 { 3 + self.r.below(8) } else { self.r.below(12) };
        let id = match kind {
            0 => {
                let id = self.node(parent, NodeKind::Frame, "Frame");
                if self.r.chance(60) {
                    let mode = self.r.pick(&[LayoutMode::Horizontal, LayoutMode::Vertical, LayoutMode::Grid]);
                    let l = AutoLayout {
                        mode,
                        wrap: mode != LayoutMode::Grid && self.r.chance(30),
                        gap: self.r.f(0.0, 16.0),
                        cross_gap: self.r.f(0.0, 8.0),
                        padding: [1.0, 2.0, self.r.f(0.0, 8.0), 4.0],
                        main_align: self.r.pick(&[MainAlign::Min, MainAlign::Center, MainAlign::Max, MainAlign::SpaceBetween]),
                        cross_align: self.r.pick(&[CrossAlign::Min, CrossAlign::Center, CrossAlign::Max, CrossAlign::Baseline]),
                        grid_columns: 1 + self.r.below(3) as u32,
                        grid_rows: 1 + self.r.below(3) as u32,
                        strokes_included: self.r.chance(30),
                        reverse_z: self.r.chance(20),
                        ..AutoLayout::default()
                    };
                    let hug = (self.r.chance(30), self.r.chance(30));
                    let n = self.doc.node_mut(id).unwrap();
                    n.layout = Some(l);
                    n.clip = self.r.chance(50);
                    if hug.0 {
                        n.child_layout.sizing_h = Sizing::Hug;
                    }
                    if hug.1 {
                        n.child_layout.sizing_v = Sizing::Hug;
                    }
                }
                if self.r.chance(20) {
                    self.doc.node_mut(id).unwrap().grids = vec![LayoutGrid::columns(), LayoutGrid::rows()];
                }
                if self.r.chance(15) {
                    let n = self.doc.node_mut(id).unwrap();
                    n.overflow = Overflow::Vertical;
                }
                for _ in 0..self.r.below(4) {
                    self.layer(id, depth + 1);
                }
                if on_page {
                    self.frames.push(id);
                }
                id
            }
            1 | 2 if depth < 3 => {
                let kind = if kind == 1 {
                    NodeKind::Group
                } else {
                    NodeKind::BooleanOp { op: self.r.pick(&[BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect, BoolOp::Exclude]) }
                };
                let id = self.node(parent, kind, "Group");
                // Groups paint nothing of their own.
                self.doc.node_mut(id).unwrap().fills.clear();
                for _ in 0..1 + self.r.below(3) {
                    let leaf = if self.r.chance(50) {
                        NodeKind::Rectangle
                    } else {
                        NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }
                    };
                    self.node(id, leaf, "Operand");
                }
                self.doc.fit_to_children(id).unwrap();
                id
            }
            3 => self.node(parent, NodeKind::Rectangle, "Rect"),
            4 => {
                let (start, sweep, inner) = if self.r.chance(50) { (0.0, std::f64::consts::TAU, 0.0) } else { (0.5, 3.0, 0.25) };
                self.node(parent, NodeKind::Ellipse { start, sweep, inner }, "Ellipse")
            }
            5 => {
                let count = 3 + self.r.below(6) as u32;
                self.node(parent, NodeKind::Polygon { count }, "Polygon")
            }
            6 => {
                let (count, inner_ratio) = (3 + self.r.below(6) as u32, self.r.f(0.25, 0.875));
                self.node(parent, NodeKind::Star { count, inner_ratio }, "Star")
            }
            7 => {
                let id = self.node(parent, NodeKind::Line, "Line");
                self.doc.node_mut(id).unwrap().height = 0.0;
                id
            }
            8 => {
                let id = self.node(parent, NodeKind::Vector { network: VectorNetwork::default().into() }, "Vector");
                let n = self.doc.node_mut(id).unwrap();
                let net = network(&mut self.r, n.width, n.height);
                n.kind = NodeKind::Vector { network: net.into() };
                if self.r.chance(40) {
                    (n.stroke.cap_start, n.stroke.cap_end) = (StrokeCap::None, StrokeCap::LineArrow);
                }
                id
            }
            9 => {
                let td = text_data(&mut self.r);
                self.node(parent, NodeKind::Text(td.into()), "Text")
            }
            10 if on_page => {
                let id = self.doc.alloc_id();
                let mut n = Node::new_section(id, "Section", 300.0, 200.0);
                n.transform = Affine::translate((self.r.f(0.0, 500.0), 600.0));
                self.doc.insert(n, parent, None).unwrap();
                for _ in 0..self.r.below(3) {
                    self.layer(id, depth + 1);
                }
                id
            }
            _ => self.node(parent, NodeKind::Slice, "Slice"),
        };
        if let Some(pl) = parent_layout {
            let fill_ok = !matches!(self.doc.node(id).map(|n| &n.kind), Some(NodeKind::Group | NodeKind::BooleanOp { .. }));
            let (fh, fv, abs) = (self.r.chance(30) && fill_ok, self.r.chance(30) && fill_ok, self.r.chance(10));
            let (col, row) = (self.r.below(u64::from(pl.grid_columns)) as u32, self.r.below(u64::from(pl.grid_rows)) as u32);
            let min = self.r.chance(20).then_some(10.0);
            let n = self.doc.node_mut(id).unwrap();
            if fh {
                n.child_layout.sizing_h = Sizing::Fill;
            }
            if fv {
                n.child_layout.sizing_v = Sizing::Fill;
            }
            n.child_layout.absolute = abs;
            n.child_layout.min_w = min;
            if pl.mode == LayoutMode::Grid {
                n.child_layout.grid_column = Some(col);
                n.child_layout.grid_row = Some(row);
                n.child_layout.grid_column_span = 1;
            }
        }
        id
    }

    /// A copy of `src`'s subtree under `parent`, each layer mirroring its original (`source`).
    fn mirror(&mut self, src: NodeId, parent: NodeId) -> NodeId {
        let mut n = self.doc.node(src).unwrap().clone();
        let kids = std::mem::take(&mut n.children);
        n.id = self.doc.alloc_id();
        n.source = Some(src);
        let id = self.doc.insert(n, parent, None).unwrap();
        for k in kids {
            self.mirror(k, id);
        }
        id
    }

    /// An instance of `main` under `parent`, its layers mirroring the main's.
    fn instance(&mut self, main: NodeId, parent: NodeId, props: BTreeMap<String, Value>) -> NodeId {
        let m = self.doc.node(main).unwrap().clone();
        let id = self.doc.alloc_id();
        let mut n = m.clone();
        (n.id, n.kind, n.name, n.parent, n.source) = (id, NodeKind::Instance { component: main, props }, "Instance".into(), None, None);
        n.children.clear();
        n.transform = Affine::translate((self.r.f(0.0, 400.0), self.r.f(400.0, 600.0)));
        self.doc.insert(n, parent, None).unwrap();
        for k in m.children {
            self.mirror(k, id);
        }
        id
    }

    /// A component with a boolean and a text property, a component set, and instances of both
    /// (with property values and overrides), and one nested two levels deep.
    fn components(&mut self, page: NodeId) {
        let comp = self.node(page, NodeKind::Component { description: "A button".into(), props: BTreeMap::new(), prop_order: Vec::new() }, "Button");
        let icon = self.node(comp, NodeKind::Rectangle, "Icon");
        let label = self.node(comp, NodeKind::Text(TextData::new("Label").into()), "Label");
        {
            let n = self.doc.node_mut(comp).unwrap();
            if let NodeKind::Component { props, .. } = &mut n.kind {
                props.insert("Show".into(), PropDef::Boolean { default: true });
                props.insert("Label".into(), PropDef::Text { default: "Label".into() });
            }
        }
        let fx = effect(&mut self.r);
        let n = self.doc.node_mut(icon).unwrap();
        n.prop_refs.insert("visible".into(), "Show".into());
        n.effects = vec![fx];
        self.doc.node_mut(label).unwrap().prop_refs.insert("characters".into(), "Label".into());
        let props = BTreeMap::from([("Show".to_string(), Value::Bool(false)), ("Label".to_string(), Value::String("Hi".into()))]);
        let inst = self.instance(comp, page, props);
        // Apply the property values and a fill override, as the engine would.
        let kids = self.doc.node(inst).unwrap().children.clone();
        for k in kids {
            let fill = Paint::solid(rgb(&mut self.r));
            let n = self.doc.node_mut(k).unwrap();
            match &mut n.kind {
                NodeKind::Text(td) => {
                    td.characters = "Hi".into();
                    td.runs.clear();
                    n.overrides.insert("characters".into());
                }
                _ => {
                    // Its main's effect cleared: an override that removes what the main has.
                    n.visible = false;
                    n.fills = vec![fill];
                    n.effects.clear();
                    n.overrides.extend(["visible".to_string(), "fills".to_string(), "effects".to_string()]);
                }
            }
        }
        // A card holding an instance of the button, and an instance of the card overriding a layer of
        // the nested button.
        let card = self.node(page, NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() }, "Card");
        // A grid whose second cell holds the nested button.
        self.doc.node_mut(card).unwrap().layout = Some(AutoLayout { mode: LayoutMode::Grid, grid_columns: 2, grid_rows: 1, ..AutoLayout::default() });
        let nested = self.instance(comp, card, BTreeMap::new());
        self.doc.node_mut(nested).unwrap().child_layout.grid_column = Some(1);
        let outer = self.instance(card, page, BTreeMap::new());
        let deep = self.doc.node(outer).unwrap().children.first().and_then(|c| self.doc.node(*c)).and_then(|c| c.children.first().copied());
        if let Some(d) = deep {
            let n = self.doc.node_mut(d).unwrap();
            n.opacity = 0.25;
            n.overrides.insert("opacity".into());
        }
        // A component set with two variants and an instance of the second.
        let set = self.node(page, NodeKind::ComponentSet { description: "States".into() }, "Toggle");
        let mut variants = Vec::new();
        for name in ["State=Off", "State=On"] {
            let v = self.node(set, NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() }, name);
            self.node(v, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Knob");
            variants.push(v);
        }
        if let Some(on) = variants.last() {
            self.instance(*on, page, BTreeMap::new());
        }
        self.frames.extend(variants);
    }

    /// Prototype interactions between random layers and frames.
    fn interactions(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        let layers = self.layers.clone();
        for id in layers {
            // Not on component layers: their instances, made already, would miss them.
            let in_component = self
                .doc
                .ancestors(id)
                .iter()
                .chain([&id])
                .any(|a| matches!(self.doc.node(*a).map(|n| &n.kind), Some(NodeKind::Component { .. } | NodeKind::ComponentSet { .. })));
            if !self.r.chance(25) || in_component || self.doc.node(id).is_some_and(|n| n.source.is_some()) {
                continue;
            }
            let dest = self.r.pick(&self.frames);
            let trigger = match self.r.below(6) {
                0 => Trigger::OnClick,
                1 => Trigger::OnHover,
                2 => Trigger::AfterDelay { ms: 10 * self.r.below(300) as u32 },
                3 => Trigger::KeyPress { key: KeyMods { shift: true, ..KeyMods::default() }.combo("K") },
                4 => Trigger::KeyPress { key: "Gamepad A".into() },
                _ => [Trigger::MouseEnter, Trigger::MouseLeave, Trigger::MouseDown, Trigger::MouseUp, Trigger::OnPress, Trigger::OnDrag]
                    [self.r.below(6) as usize]
                    .clone(),
            };
            let action = match self.r.below(8) {
                0 | 1 => Action::Navigate { dest, preserve_scroll: self.r.chance(50) },
                2 => Action::OpenOverlay {
                    dest,
                    // One setting per overlay (its frame carries it).
                    position: [OverlayPosition::Center, OverlayPosition::TopLeft, OverlayPosition::BottomRight, OverlayPosition::Manual]
                        [(dest.0 % 4) as usize],
                    close_on_outside: true,
                    background: Some(Color::new(0.0, 0.0, 0.0, 0.5)),
                    offset: None,
                    anchor: OverlayAnchor::Screen,
                },
                3 => Action::SwapOverlay { dest },
                4 => Action::ChangeTo { dest },
                5 => Action::Back,
                6 => Action::CloseOverlay,
                _ => Action::OpenUrl { url: "https://example.com".into(), new_tab: true },
            };
            let d = self.r.pick(&[Direction::Left, Direction::Right, Direction::Top, Direction::Bottom]);
            let transition = self.r.pick(&[
                Transition::Instant,
                Transition::Dissolve,
                Transition::SmartAnimate,
                Transition::MoveIn { direction: d },
                Transition::MoveOut { direction: d },
                Transition::Push { direction: d },
                Transition::SlideIn { direction: d },
                Transition::SlideOut { direction: d },
            ]);
            let easing = self.r.pick(&[
                Easing::Linear,
                Easing::EaseIn,
                Easing::EaseOut,
                Easing::EaseInOut,
                Easing::EaseInBack,
                Easing::EaseOutBack,
                Easing::EaseInOutBack,
                Easing::Gentle,
                Easing::CustomBezier { x1: 0.25, y1: 0.125, x2: 0.5, y2: 1.0 },
            ]);
            let it = Interaction {
                trigger,
                actions: vec![action],
                transition,
                duration_ms: 10 * (1 + self.r.below(100) as u32),
                easing,
                delay_ms: 0,
                bound: Default::default(),
            };
            let fixed = self.r.chance(20);
            let n = self.doc.node_mut(id).unwrap();
            n.interactions.push(it);
            if fixed {
                n.scroll_position = ScrollPosition::Fixed;
            }
        }
    }
}

/// A random document: one or two pages of random layers, components and instances, flows and
/// interactions.
pub(super) fn generate(seed: u64) -> Document {
    let mut doc = Document::new(format!("Generated {seed}"));
    let (image, _, _) = crate::add_image(&mut doc, super::tests::png()).unwrap();
    let mut g = Gen { r: Lcg(seed.wrapping_mul(0x9E37_79B9).wrapping_add(17)), doc, image, frames: Vec::new(), layers: Vec::new() };
    let mut pages = vec![g.doc.first_page().unwrap()];
    if g.r.chance(40) {
        pages.push(g.doc.add_page("Second"));
    }
    for (i, page) in pages.iter().enumerate() {
        let bg = rgb(&mut g.r);
        if let Some(NodeKind::Page { background, .. }) = g.doc.node_mut(*page).map(|n| &mut n.kind) {
            *background = bg;
        }
        for _ in 0..1 + g.r.below(5) {
            g.layer(*page, 0);
        }
        if i == 0 {
            g.components(*page);
        }
        let start = g.doc.node(*page).unwrap().children.iter().copied().find(|c| g.frames.contains(c));
        if let (Some(start), Some(NodeKind::Page { flows, .. })) = (start, g.doc.node_mut(*page).map(|n| &mut n.kind)) {
            flows.push(Flow { name: "Main flow".into(), start, description: String::new(), formatted: false });
        }
    }
    g.interactions();
    g.doc
}

// ---- comparing documents ----

/// What a round trip can't bring back as written, made the same on both sides: ids become
/// positions in the layer order; instance layers lose their links (the engine relinks them);
/// values the format holds another way are converted (solid alpha into the paint's opacity,
/// letter spacing in percent into pixels, list styles spelled out per paragraph).
fn normalize(n: &mut Node, ix: &dyn Fn(NodeId) -> NodeId) {
    n.id = ix(n.id);
    n.parent = n.parent.map(ix);
    n.children = n.children.iter().map(|c| ix(*c)).collect();
    n.source = None;
    n.overrides.clear();
    n.constrain_proportions = false;
    // A text's resize mode is its sizing (the editor keeps them together; generated documents
    // don't): auto width hugs both axes, auto height its height.
    if let NodeKind::Text(t) = &mut n.kind {
        // The size an opened file keeps for auto-size text is the layer's size, compared as that.
        t.saved_size = None;
        let cl = &mut n.child_layout;
        let hug = |s: &mut Sizing| *s = if *s == Sizing::Fixed { Sizing::Hug } else { *s };
        match t.auto_resize {
            TextAutoResize::WidthAndHeight => [&mut cl.sizing_h, &mut cl.sizing_v].into_iter().for_each(hug),
            TextAutoResize::Height => hug(&mut cl.sizing_v),
            _ => {}
        }
    }
    let fold = |ps: &mut Vec<Paint>| {
        for p in ps.iter_mut() {
            if let PaintKind::Solid { color } = &mut p.kind {
                p.opacity *= color.a;
                color.a = 1.0;
            }
            if p.blend == BlendMode::PassThrough {
                p.blend = BlendMode::Normal;
            }
        }
    };
    fold(&mut n.fills);
    fold(&mut n.strokes);
    for e in &mut n.effects {
        match &mut e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) if s.blend == BlendMode::PassThrough => s.blend = BlendMode::Normal,
            // A grain as tall as it is wide has no height of its own.
            EffectKind::Noise(Noise { size, size_y, .. }) | EffectKind::Texture(Texture { size, size_y, .. }) if *size_y == Some(*size) => {
                *size_y = None
            }
            _ => {}
        }
    }
    if let Some(l) = &mut n.layout {
        // Track counts only matter (and are only written) for grids.
        if l.mode != LayoutMode::Grid {
            let d = AutoLayout::default();
            (l.grid_columns, l.grid_rows) = (d.grid_columns, d.grid_rows);
        }
        // Equal (one-share) tracks say what no track list says.
        for tracks in [&mut l.column_tracks, &mut l.row_tracks] {
            if tracks.iter().all(|t| *t == GridTrack::default()) {
                tracks.clear();
            }
        }
    }
    n.child_layout.grid_align_h = None;
    n.child_layout.grid_align_v = None;
    if n.stroke.cap_start == StrokeCap::ReversedTriangle {
        n.stroke.cap_start = StrokeCap::TriangleArrow;
    }
    if n.stroke.cap_end == StrokeCap::ReversedTriangle {
        n.stroke.cap_end = StrokeCap::TriangleArrow;
    }
    let mut ends = true;
    match &mut n.kind {
        NodeKind::Instance { component, props } => {
            *component = ix(*component);
            for v in props.values_mut() {
                if let Some(c) = v.as_u64() {
                    *v = Value::from(ix(NodeId(c)).0);
                }
            }
        }
        NodeKind::Component { props, .. } => {
            for d in props.values_mut() {
                if let PropDef::InstanceSwap { default, preferred } = d {
                    *default = ix(*default);
                    preferred.clear();
                }
            }
        }
        NodeKind::Page { flows, .. } => {
            for f in flows {
                f.start = ix(f.start);
            }
        }
        NodeKind::Text(td) => {
            // The text's own fills are the layer's; runs without fills keep showing the layer's.
            if let Some(f) = td.style.fills.take() {
                let layer = std::mem::replace(&mut n.fills, f);
                for r in &mut td.runs {
                    r.style.fills.get_or_insert_with(|| layer.clone());
                }
            }
            let px = |s: &mut TextStyle| {
                if let LetterSpacing::Percent(p) = s.letter_spacing {
                    s.letter_spacing = if p == 0.0 { LetterSpacing::default() } else { LetterSpacing::Pixels(p / 100.0 * s.font_size) };
                }
                s.style_id = None;
                if let Some(f) = &mut s.fills {
                    fold(f);
                }
            };
            px(&mut td.style);
            for r in &mut td.runs {
                px(&mut r.style);
            }
            td.paragraphs = (0..td.paragraph_count()).map(|p| ParaList { indent: 0, ..td.para_list(p) }).collect();
            td.list = ListStyle::None;
        }
        NodeKind::Vector { network } => {
            let mut degree = vec![0usize; network.vertices.len()];
            for s in &network.segments {
                for i in [s.a, s.b] {
                    if let Some(d) = degree.get_mut(i) {
                        *d += 1;
                    }
                }
            }
            ends = degree.contains(&1);
            for v in &mut network.vertices {
                v.cap = None;
                v.join = None;
            }
        }
        _ => {}
    }
    // One cap for both ends, except where a vector's end points carry them.
    if !ends || !matches!(n.kind, NodeKind::Vector { .. }) {
        n.stroke.cap_end = n.stroke.cap_start;
    }
    for it in &mut n.interactions {
        figcraft_doc::proto::walk_mut(&mut it.actions, &mut |a| match a {
            Action::Navigate { dest, .. }
            | Action::OpenOverlay { dest, .. }
            | Action::SwapOverlay { dest }
            | Action::ChangeTo { dest }
            | Action::ScrollTo { dest, .. }
            | Action::Video { dest, .. } => *dest = ix(*dest),
            _ => {}
        });
        let animated = it.actions.iter().any(|a| {
            matches!(
                a,
                Action::Navigate { .. } | Action::OpenOverlay { .. } | Action::SwapOverlay { .. } | Action::ChangeTo { .. } | Action::ScrollTo { .. }
            )
        });
        if !animated || it.transition == Transition::Instant {
            it.transition = Transition::Instant;
            it.duration_ms = 300;
            it.easing = Easing::default();
        }
    }
}

/// Every layer (pages first, depth-first) as JSON, normalized.
fn canon(doc: &Document) -> Vec<Value> {
    let order: Vec<NodeId> = doc.pages.iter().flat_map(|p| doc.subtree(*p)).collect();
    let index: BTreeMap<NodeId, u64> = order.iter().zip(0..).map(|(id, i)| (*id, i)).collect();
    let ix = |id: NodeId| NodeId(index.get(&id).copied().unwrap_or(u64::MAX));
    order
        .iter()
        .map(|id| {
            let mut n = doc.node(*id).unwrap().clone();
            normalize(&mut n, &ix);
            let mut v = serde_json::to_value(&n).unwrap();
            // Written even when it's the identity: near-identity read back must compare.
            v["transform"] = serde_json::json!(n.transform.as_coeffs());
            // `.fig` has nowhere to keep a layer's token; importing mints a new one.
            v.as_object_mut().unwrap().remove("guid");
            v
        })
        .collect()
}

/// `a` and `b` agree: the same structure, numbers within a relative tolerance.
fn close(a: &Value, b: &Value, path: &str) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            if (x - y).abs() <= 2e-3 * x.abs().max(y.abs()).max(1.0) { Ok(()) } else { Err(format!("{path}: {x} vs {y}")) }
        }
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()).collect::<BTreeSet<_>>() {
                let null = Value::Null;
                close(x.get(k).unwrap_or(&null), y.get(k).unwrap_or(&null), &format!("{path}.{k}"))?;
            }
            Ok(())
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).enumerate().try_for_each(|(i, (p, q))| close(p, q, &format!("{path}[{i}]")))
        }
        _ if a == b => Ok(()),
        _ => Err(format!("{path}: {a} vs {b}")),
    }
}

fn assert_same(a: &Document, b: &Document, what: &str) {
    let (x, y) = (canon(a), canon(b));
    let names = |c: &[Value]| c.iter().map(|v| v["name"].as_str().unwrap_or("").to_string()).collect::<Vec<_>>();
    assert_eq!(names(&x), names(&y), "{what}: layer trees differ");
    for (p, q) in x.iter().zip(&y) {
        if let Err(e) = close(p, q, p["name"].as_str().unwrap_or("?")) {
            panic!("{what}: {e}\nwritten:  {p}\nread back: {q}");
        }
    }
}

/// Export `doc`, import the file, and compare.
fn round_trip(doc: &Document, what: &str) -> (Document, Vec<String>) {
    let (bytes, warnings) = export(doc, None).unwrap();
    let (back, _) = import(&bytes, "x").unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_same(doc, &back, what);
    (back, warnings)
}

#[test]
fn generated_documents_round_trip() {
    for seed in 0..60 {
        let doc = generate(seed);
        round_trip(&doc, &format!("seed {seed}"));
    }
}

#[test]
fn a_boolean_groups_corner_radius_round_trips() {
    let mut doc = Document::new("t");
    let page = doc.first_page().unwrap();
    let g = doc.create(page, NodeKind::BooleanOp { op: BoolOp::Union }, "G", 0.0, 0.0, 0.0, 0.0).unwrap();
    doc.create(g, NodeKind::Rectangle, "A", 0.0, 0.0, 200.0, 100.0).unwrap();
    doc.create(g, NodeKind::Rectangle, "B", 150.0, 0.0, 100.0, 200.0).unwrap();
    doc.fit_to_children(g).unwrap();
    doc.get_mut(g).unwrap().corners = Corners { radii: [20.0; 4], smoothing: 0.6, ..Corners::default() };
    let (back, _) = round_trip(&doc, "boolean radius");
    let n = back.nodes().find(|n| matches!(n.kind, NodeKind::BooleanOp { .. })).unwrap();
    assert!(n.corners.radii.iter().all(|r| (r - 20.0).abs() < 1e-4), "{:?}", n.corners);
    assert!((n.corners.smoothing - 0.6).abs() < 1e-4, "{:?}", n.corners);
}

#[test]
fn a_fill_hidden_from_exports_is_written_with_a_warning() {
    let mut doc = Document::new("t");
    let page = doc.first_page().unwrap();
    let r = doc.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    let mut fill = Paint::solid(Color::BLACK);
    doc.get_mut(r).unwrap().fills = vec![fill.clone()];
    assert!(!export(&doc, None).unwrap().1.iter().any(|w| w.contains("hidden from exports")), "an ordinary fill is no loss");
    fill.show_in_export = false;
    doc.get_mut(r).unwrap().fills = vec![fill];
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("hidden from exports")), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    assert_eq!(back.nodes().find(|n| n.name == "R").unwrap().fills.len(), 1, "the fill itself is kept");
}

#[test]
fn a_shader_effect_is_left_out_with_a_warning_and_the_others_kept() {
    let mut doc = Document::new("t");
    let page = doc.first_page().unwrap();
    let r = doc.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    let (shadow, blur) = (Effect::drop_shadow(), Effect::of_type("layerBlur").unwrap());
    doc.get_mut(r).unwrap().effects = vec![shadow.clone(), Effect::shader(), blur.clone()];
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("shader")), "{warnings:?}");
    let (back, _) = import(&bytes, "x").unwrap();
    let n = back.nodes().find(|n| n.name == "R").unwrap();
    let kinds: Vec<&str> = n.effects.iter().map(Effect::label).collect();
    assert_eq!(kinds, vec![shadow.label(), blur.label()], "the rest keep their order");
}

/// A tile grid placed away from its layer's corner (a boolean group's, #3423) has no field in the
/// file: the export says so, and an upright grid at the corner says nothing.
#[test]
fn a_tile_grid_placed_in_its_layer_is_a_warning() {
    use figcraft_doc::color::{ImageScaleMode, Paint, PaintKind};
    for (placement, warns) in [([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], false), ([0.0, 1.0, -1.0, 0.0, 30.0, -12.0], true)] {
        let mut doc = Document::new("t");
        let page = doc.first_page().unwrap();
        let r = doc.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
        let mut paint = Paint::image("tiles", ImageScaleMode::Tile);
        if let PaintKind::Image(img) = &mut paint.kind {
            img.tile_transform = placement;
        }
        doc.get_mut(r).unwrap().fills = vec![paint];
        let (_, warnings) = export(&doc, None).unwrap();
        assert_eq!(warnings.iter().any(|w| w.contains("tiled images")), warns, "{placement:?}: {warnings:?}");
    }
}

#[test]
fn round_trip_keeps_the_details() {
    let doc = generate(3);
    let (back, warnings) = round_trip(&doc, "seed 3");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(back.name, doc.name);
    assert_eq!(back.images.len(), doc.images.len(), "the image comes back with its bytes");
    let inst =
        back.nodes().find(|n| n.name == "Instance" && matches!(&n.kind, NodeKind::Instance { props, .. } if props.contains_key("Label"))).unwrap();
    let NodeKind::Instance { component, props } = &inst.kind else { panic!() };
    assert_eq!(back.node(*component).map(|c| c.name.as_str()), Some("Button"));
    assert_eq!(props.get("Label"), Some(&Value::String("Hi".into())));
    let label = inst.children.iter().filter_map(|c| back.node(*c)).find_map(|c| c.kind.text()).unwrap();
    assert_eq!(label.characters, "Hi");
}

#[test]
fn vector_region_paints_round_trip() {
    let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y));
    let mut doc = Document::new("regions");
    let page = doc.first_page().unwrap();
    let mut two = VectorNetwork::from_points(&square, true);
    let again = two.regions[0].clone();
    two.regions.push(again);
    let mut half = Paint::solid(Color { r: 0.25, g: 0.5, b: 0.75, a: 1.0 });
    half.opacity = 0.5;
    let gradient = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    two.regions[0].fills = Some(vec![half, gradient]);
    two.regions[1].fills = Some(Vec::new());
    let id = doc.create(page, NodeKind::Vector { network: two.into() }, "Painted", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.node_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let inherit = VectorNetwork::from_points(&square, true);
    let id2 = doc.create(page, NodeKind::Vector { network: inherit.into() }, "Inherits", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.node_mut(id2).unwrap().fills = vec![Paint::solid(Color::BLACK)];

    let (back, warnings) = round_trip(&doc, "region paints");
    assert!(!warnings.iter().any(|w| w.contains("region")), "{warnings:?}");
    let regions_of = |d: &Document, name: &str| match d.nodes().find(|n| n.name == name).map(|n| &n.kind) {
        Some(NodeKind::Vector { network }) => network.regions.clone(),
        k => panic!("{name}: {k:?}"),
    };
    let painted = regions_of(&back, "Painted");
    assert_eq!(painted.len(), 2);
    let fills = painted[0].fills.as_ref().expect("the first region keeps its paints");
    assert_eq!(fills.len(), 2);
    assert!(matches!(&fills[0].kind, PaintKind::Solid { .. }) && (fills[0].opacity - 0.5).abs() < 1e-6);
    assert!(matches!(&fills[1].kind, PaintKind::Gradient(_)));
    assert_eq!(painted[1].fills, Some(Vec::new()), "an unfilled region stays unfilled");
    assert_eq!(regions_of(&back, "Inherits")[0].fills, None, "a region with no paints of its own still shows the layer's");
}

#[test]
fn fig_export_warns_when_inherited_region_paints_have_a_paint_frame() {
    let mut doc = generate(3);
    let id = doc
        .nodes()
        .find_map(|node| match &node.kind {
            NodeKind::Vector { network } if !network.regions.is_empty() => Some(node.id),
            _ => None,
        })
        .unwrap();
    let node = doc.node_mut(id).unwrap();
    let NodeKind::Vector { network } = &mut node.kind else { panic!("expected vector fixture") };
    let region = network.regions.first_mut().unwrap();
    region.fills = None;
    region.paint_space = Some(RegionPaintSpace { width: 20.0, height: 10.0, transform: Affine::translate((4.0, 8.0)) });
    let text = "vector region paint frames were left out (their gradients and images follow the layer's box)";

    let (_, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|warning| warning == text), "{warnings:?}");

    let mut plain = doc;
    let node = plain.node_mut(id).unwrap();
    let NodeKind::Vector { network } = &mut node.kind else { panic!("expected vector fixture") };
    network.regions[0].paint_space = None;
    network.regions[0].fills = Some(vec![Paint::solid(Color::BLACK)]);
    let (_, warnings) = export(&plain, None).unwrap();
    assert!(!warnings.iter().any(|warning| warning.contains("region paint")), "{warnings:?}");
}

#[test]
fn written_files_decode_and_list_parents_first() {
    for seed in 0..20 {
        let doc = generate(seed);
        let (bytes, _) = export(&doc, Some(&super::tests::png())).unwrap();
        let archive = Archive::open(&bytes).unwrap();
        let (schema, message) = decode_canvas(&archive.canvas).unwrap();
        let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
        let guid = |v: &Kv| format!("{}:{}", v.get("sessionID").unwrap().f64().unwrap(), v.get("localID").unwrap().f64().unwrap());
        let blobs = msg.get("blobs").unwrap().list().len();
        let mut seen = BTreeSet::new();
        let changes = msg.get("nodeChanges").unwrap().list();
        for nc in changes {
            let id = guid(nc.get("guid").unwrap());
            if nc.get("type").and_then(Kv::str) == Some("DOCUMENT") {
                assert!(nc.get("parentIndex").is_none());
            } else {
                let parent = guid(nc.get("parentIndex").unwrap().get("guid").unwrap());
                assert!(seen.contains(&parent), "seed {seed}: {id} is listed before its parent {parent}");
            }
            assert!(seen.insert(id), "seed {seed}: GUIDs are unique");
            for p in nc.get("fillGeometry").map(Kv::list).unwrap_or_default() {
                assert!((p.get("commandsBlob").unwrap().f64().unwrap() as usize) < blobs);
            }
            for p in nc.get("fillPaints").map(Kv::list).unwrap_or_default() {
                if let Some(h) = p.get("image").and_then(|i| i.get("hash")).and_then(Kv::bytes) {
                    let hex: String = h.iter().map(|b| format!("{b:02x}")).collect();
                    assert!(archive.image(&hex).is_some(), "seed {seed}: image {hex} is in the file");
                }
            }
        }
        // Every layer once, except instance layers (their main says them).
        let inside = |id: NodeId| doc.ancestors(id).iter().any(|a| matches!(doc.node(*a).map(|n| &n.kind), Some(NodeKind::Instance { .. })));
        let expected = doc.pages.iter().flat_map(|p| doc.subtree(*p)).filter(|id| !inside(*id)).count() + 1;
        assert_eq!(changes.len(), expected, "seed {seed}");
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
        assert!(crate::read_member(&mut z, "thumbnail.png", 1 << 20).is_ok());
    }
}

/// The written fill and stroke outlines of the one layer of type `kind`.
fn written_outlines(doc: &Document, kind: &str) -> Vec<Vec<u8>> {
    let (bytes, _) = export(doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let blobs = msg.get("blobs").unwrap().list();
    let changes = msg.get("nodeChanges").unwrap().list();
    let nc = changes.iter().find(|nc| nc.get("type").and_then(Kv::str) == Some(kind)).unwrap();
    ["fillGeometry", "strokeGeometry"]
        .iter()
        .map(|key| {
            let paths = nc.get(key).map(Kv::list).unwrap_or_default();
            let blob = paths.first().unwrap_or_else(|| panic!("{key} is written")).get("commandsBlob").unwrap().f64().unwrap() as usize;
            blobs[blob].get("bytes").and_then(Kv::bytes).unwrap().to_vec()
        })
        .collect()
}

#[test]
fn a_border_is_written_along_corners_smoothed_by_side() {
    let mut doc = Document::new("capsule");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 40.0).unwrap();
    let n = doc.node_mut(id).unwrap();
    (n.fills, n.strokes) = (vec![Paint::solid(Color::WHITE)], vec![Paint::solid(Color::BLACK)]);
    (n.stroke.weight, n.stroke.align) = (2.0, StrokeAlign::Inside);
    (n.corners.radii, n.corners.smoothing) = ([20.0; 4], 0.6);
    for by_side in [false, true] {
        doc.node_mut(id).unwrap().corners.smooth_by_side = by_side;
        let written = written_outlines(&doc, "ROUNDED_RECTANGLE");
        assert!(
            written[1].len() > written[0].len() && written[1].starts_with(&written[0]),
            "by side {by_side}: the border's outer edge is the shape's"
        );
    }
}

#[test]
fn closed_vector_geometry_is_written_with_its_corner_smoothing() {
    // A closed vector with rounded points: its written fill and stroke outlines take the layer's
    // corner smoothing, and the smoothing and each point's radius come back on import.
    let mut doc = Document::new("smoothing");
    let page = doc.first_page().unwrap();
    let mut network = VectorNetwork::from_points(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y)), true);
    for (v, r) in network.vertices.iter_mut().zip([20.0, 0.0, 10.0, 0.0]) {
        v.radius = r;
    }
    let id = doc.create(page, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.node_mut(id).unwrap().strokes = vec![Paint::solid(Color::BLACK)];
    let outlines = |doc: &Document| written_outlines(doc, "VECTOR");
    let plain = outlines(&doc);
    doc.node_mut(id).unwrap().corners.smoothing = 0.6;
    let smoothed = outlines(&doc);
    assert_ne!(smoothed[0], plain[0], "the fill outline takes the smoothing");
    assert_ne!(smoothed[1], plain[1], "the stroke outline takes the smoothing");
    let (back, _) = round_trip(&doc, "smoothed vector");
    let v = back.nodes().find(|n| matches!(n.kind, NodeKind::Vector { .. })).unwrap();
    assert!((v.corners.smoothing - 0.6).abs() < 1e-6, "smoothing comes back: {}", v.corners.smoothing);
    let NodeKind::Vector { network } = &v.kind else { panic!("vector") };
    let radii: Vec<f64> = network.vertices.iter().map(|x| x.radius).collect();
    assert_eq!(radii, vec![20.0, 0.0, 10.0, 0.0], "each point keeps its own radius");
}

#[test]
fn sharp_points_on_a_rounded_vector_stay_sharp() {
    // A point without a radius takes the layer's when read, so a sharp point on a vector with a
    // layer radius is written with its own zero.
    let mut doc = Document::new("sharp point");
    let page = doc.first_page().unwrap();
    let mut network = VectorNetwork::from_points(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y)), true);
    for (v, r) in network.vertices.iter_mut().zip([8.0, 0.0, 8.0, 0.0]) {
        v.radius = r;
    }
    let id = doc.create(page, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 100.0, 100.0).unwrap();
    doc.node_mut(id).unwrap().corners.radii = [8.0; 4];
    let (back, _) = round_trip(&doc, "sharp point");
    let v = back.nodes().find(|n| matches!(n.kind, NodeKind::Vector { .. })).unwrap();
    let NodeKind::Vector { network } = &v.kind else { panic!("vector") };
    let radii: Vec<f64> = network.vertices.iter().map(|x| x.radius).collect();
    assert_eq!(radii, vec![8.0, 0.0, 8.0, 0.0]);
}

#[test]
fn the_written_schema_parses_and_round_trips() {
    let schema = Schema::parse(export::SCHEMA).unwrap();
    let back = Schema::decode(&encode::schema(&schema)).unwrap();
    assert_eq!(back.defs.len(), schema.defs.len());
    for (a, b) in schema.defs.iter().zip(&back.defs) {
        assert_eq!(a.name, b.name);
        assert_eq!(
            a.fields.iter().map(|f| (&f.name, f.ty, f.array, f.value)).collect::<Vec<_>>(),
            b.fields.iter().map(|f| (&f.name, f.ty, f.array, f.value)).collect::<Vec<_>>()
        );
    }
    assert!(Schema::parse("message M nope x").is_err());
    assert!(Schema::parse("thing M").is_err());
}

/// A random value of type `ty` as the decoder would read it back.
fn random_value<'s>(s: &'s Schema, ty: Type, r: &mut Lcg, depth: usize) -> Kv<'s> {
    match ty {
        Type::Bool => Kv::Bool(r.chance(50)),
        Type::Byte => Kv::Uint(r.below(256)),
        Type::Int => Kv::Int(r.next() as i32 as i64),
        Type::Uint => Kv::Uint(u64::from(r.next() as u32)),
        Type::Float => Kv::Float(r.pick(&[0.0, 1.5, -2.25, 1e-3, 3.0e7, -1e20])),
        Type::Str => Kv::Str((0..r.below(6)).map(|_| r.pick(&['a', 'é', '😀', ' '])).collect()),
        Type::Int64 => Kv::Int(r.next() as i64 - (1 << 30)),
        Type::Uint64 => Kv::Uint(r.next()),
        Type::Def(i) => random_def(s, i, r, depth + 1),
    }
}

fn random_def<'s>(s: &'s Schema, i: usize, r: &mut Lcg, depth: usize) -> Kv<'s> {
    let d = &s.defs[i];
    let field = |f: &'s super::kiwi::Field, r: &mut Lcg| -> Kv<'s> {
        let ty = f.ty.unwrap();
        if !f.array {
            return random_value(s, ty, r, depth);
        }
        let n = if depth > 3 { 0 } else { r.below(3) };
        if ty == Type::Byte {
            return Kv::Bytes((0..n * 3).map(|_| r.next() as u8).collect());
        }
        Kv::Array((0..n).map(|_| random_value(s, ty, r, depth)).collect())
    };
    match d.kind {
        Kind::Enum => Kv::Enum(d.fields[r.below(d.fields.len() as u64) as usize].name.as_str()),
        Kind::Struct => Kv::Object(d.fields.iter().map(|f| (f.name.as_str(), field(f, r))).collect()),
        Kind::Message => {
            let mut out = Vec::new();
            if depth <= 4 {
                for f in &d.fields {
                    if r.chance(30) {
                        out.push((f.name.as_str(), field(f, r)));
                    }
                }
            }
            Kv::Object(out)
        }
    }
}

#[test]
fn encoder_output_always_decodes_to_the_same_values() {
    let schema = Schema::parse(export::SCHEMA).unwrap();
    let mut r = Lcg(5);
    for (i, d) in schema.defs.iter().enumerate() {
        if d.kind != Kind::Message {
            continue;
        }
        for _ in 0..20 {
            let v = random_def(&schema, i, &mut r, 0);
            let bytes = encode::message(&schema, i, &v).unwrap();
            assert_eq!(schema.decode_message(i, &bytes).unwrap(), v, "{}", d.name);
        }
    }
}

#[test]
fn the_encoder_refuses_what_the_schema_cant_hold() {
    let schema = Schema::parse("struct V float x, float y\nmessage M V v, uint n, string s, bool b").unwrap();
    let bad = [
        Kv::Object(vec![("v", Kv::Object(vec![("x", Kv::Float(f32::NAN)), ("y", Kv::Float(0.0))]))]),
        Kv::Object(vec![("v", Kv::Object(vec![("x", Kv::Float(1.0))]))]),
        Kv::Object(vec![("n", Kv::Int(-1))]),
        Kv::Object(vec![("n", Kv::Uint(1 << 40))]),
        Kv::Object(vec![("nope", Kv::Bool(true))]),
        Kv::Object(vec![("s", Kv::Bool(true))]),
        Kv::Array(vec![]),
    ];
    for v in &bad {
        assert!(encode::message(&schema, 1, v).is_err(), "{v:?}");
    }
    // NULs inside strings are dropped rather than ending them early.
    let ok = Kv::Object(vec![("s", Kv::Str("a\0b".into())), ("b", Kv::Bool(true))]);
    let back = schema.decode_message(1, &encode::message(&schema, 1, &ok).unwrap()).unwrap();
    assert_eq!(back.get("s"), Some(&Kv::Str("ab".into())));
    assert_eq!(back.get("b"), Some(&Kv::Bool(true)));
}

#[test]
fn junk_documents_never_panic() {
    for seed in 0..40 {
        let mut doc = generate(seed);
        let mut r = Lcg(seed + 99);
        let ids: Vec<NodeId> = doc.ids().collect();
        let junk = [f64::NAN, f64::INFINITY, -1e300, 1e300, -5.0, 0.0];
        for id in ids {
            if !r.chance(40) {
                continue;
            }
            let Some(n) = doc.node_mut(id) else { continue };
            n.width = r.pick(&junk);
            n.transform = Affine::new([r.pick(&junk), 0.0, 0.0, 1.0, r.pick(&junk), 0.0]);
            n.opacity = f32::NAN;
            n.name.push('\0');
            n.stroke.weight = r.pick(&junk);
            n.stroke.dashes.push(f64::NAN);
            n.corners.radii[1] = f64::INFINITY;
            n.child_layout.grid_column = Some(u32::MAX);
            for p in &mut n.fills {
                match &mut p.kind {
                    PaintKind::Gradient(g) => g.from = (f64::NAN, 0.0),
                    PaintKind::Image(img) => img.image = "missing".into(),
                    _ => p.opacity = f32::INFINITY,
                }
            }
            if let Some(l) = &mut n.layout {
                l.grid_columns = u32::MAX;
                l.gap = f64::NAN;
            }
            n.interactions.push(Interaction {
                trigger: Trigger::KeyPress { key: "Hyper+\u{0}".into() },
                actions: vec![Action::Navigate { dest: NodeId(u64::MAX), preserve_scroll: false }],
                transition: Transition::Instant,
                duration_ms: u32::MAX,
                easing: Easing::default(),
                delay_ms: u32::MAX,
                bound: Default::default(),
            });
            match &mut n.kind {
                NodeKind::Vector { network } => {
                    network.segments.push(figcraft_doc::Segment::line(0, 99));
                    if let Some(v) = network.vertices.first_mut() {
                        v.x = f64::NAN;
                    }
                }
                NodeKind::Text(td) => {
                    td.characters.push_str("\0\u{FFFF}");
                    td.runs.push(StyleRun { start: 5, end: 1, style: TextStyle::default() });
                }
                NodeKind::Instance { component, props } => {
                    *component = NodeId(u64::MAX - 1);
                    props.insert("x".into(), Value::from(-1));
                }
                NodeKind::Polygon { count } => *count = u32::MAX,
                NodeKind::Ellipse { sweep, .. } => *sweep = f64::NAN,
                _ => {}
            }
        }
        if let Ok((bytes, _)) = export(&doc, None) {
            let _ = import(&bytes, "x");
        }
    }
}

/// Grid track sizes reach the file and come back: fixed px, fractional fill and hug tracks, and a
/// track the format has no name for leaves an equal track behind instead of failing the write.
#[test]
fn grid_track_sizes_round_trip() {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let grid = doc.create(page, NodeKind::Frame, "Grid", 0.0, 0.0, 400.0, 200.0).unwrap();
    {
        let node = doc.node_mut(grid).unwrap();
        node.layout = Some(AutoLayout {
            mode: LayoutMode::Grid,
            grid_columns: 3,
            grid_rows: 2,
            column_tracks: vec![GridTrack::fixed(120.0), GridTrack::fill(2.0), GridTrack::hug()],
            row_tracks: vec![GridTrack::fill(1.0), GridTrack::fixed(50.0)],
            ..AutoLayout::default()
        });
    }
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, iw) = import(&bytes, "File").unwrap();
    assert!(iw.is_empty(), "{iw:?}");
    let l = back.node(back.pages[0]).and_then(|p| p.children.first()).and_then(|c| back.node(*c)).and_then(|n| n.layout.clone()).unwrap();
    assert_eq!(l.column_tracks, vec![GridTrack::fixed(120.0), GridTrack::fill(2.0), GridTrack::hug()]);
    assert_eq!(l.row_tracks, vec![GridTrack::fill(1.0), GridTrack::fixed(50.0)]);

    // A negative fixed track is no size the format can name: the write still succeeds, the track
    // falls back to an equal one, and the warning says so.
    let mut odd = doc.clone();
    if let Some(l) = odd.node_mut(grid).and_then(|n| n.layout.as_mut()) {
        l.column_tracks[0] = GridTrack::fixed(-5.0);
    }
    let (bytes, warnings) = export(&odd, None).unwrap();
    assert_eq!(warnings, vec!["grid tracks whose size the format can't hold were written as equal tracks".to_string()]);
    let (back, _) = import(&bytes, "File").unwrap();
    let l = back.node(back.pages[0]).and_then(|p| p.children.first()).and_then(|c| back.node(*c)).and_then(|n| n.layout.clone()).unwrap();
    assert_eq!(l.column_tracks[0], GridTrack::fill(1.0), "an unwritable track reads back equal");
}

/// An instance layer whose grid tracks are equal doesn't read back its main layer's track sizes.
#[test]
fn instance_grid_tracks_clear_the_mains_sizes() {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let main = doc
        .create(
            page,
            NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
            "Main",
            0.0,
            0.0,
            400.0,
            200.0,
        )
        .unwrap();
    let grid = doc.create(main, NodeKind::Frame, "Grid", 0.0, 0.0, 400.0, 200.0).unwrap();
    let layout = AutoLayout {
        mode: LayoutMode::Grid,
        grid_columns: 2,
        grid_rows: 1,
        column_tracks: vec![GridTrack::fixed(120.0); 2],
        ..AutoLayout::default()
    };
    doc.node_mut(grid).unwrap().layout = Some(layout.clone());
    let inst = doc.alloc_id();
    let mut n = doc.node(main).unwrap().clone();
    (n.id, n.kind, n.parent, n.children) = (inst, NodeKind::Instance { component: main, props: BTreeMap::new() }, None, Vec::new());
    doc.insert(n, page, None).unwrap();
    let mut layer = doc.node(grid).unwrap().clone();
    (layer.id, layer.parent, layer.source) = (doc.alloc_id(), None, Some(grid));
    layer.layout = Some(AutoLayout { column_tracks: Vec::new(), ..layout });
    doc.insert(layer, inst, None).unwrap();
    let (bytes, _) = export(&doc, None).unwrap();
    let (back, _) = import(&bytes, "File").unwrap();
    let tracks = |inside: bool| {
        let n = back.nodes().find(|n| {
            n.name == "Grid"
                && back.ancestors(n.id).iter().any(|a| matches!(back.node(*a).map(|p| &p.kind), Some(NodeKind::Instance { .. }))) == inside
        });
        n.and_then(|n| n.layout.clone()).unwrap().column_tracks
    };
    assert_eq!(tracks(false), vec![GridTrack::fixed(120.0); 2]);
    assert!(tracks(true).iter().all(|t| *t == GridTrack::fill(1.0)), "{:?}", tracks(true));
}

/// A frame's own min/max size survives whatever its parent is, not only under auto layout.
#[test]
fn frame_size_limits_survive_without_auto_layout_parent() {
    fn limits(doc: &Document) -> [Option<f64>; 4] {
        let (bytes, ew) = export(doc, None).unwrap();
        let (back, iw) = import(&bytes, "File").unwrap();
        assert!(ew.is_empty() && iw.is_empty(), "export {ew:?}, import {iw:?}");
        let cl = &back.nodes().find(|n| n.name == "Subject").unwrap().child_layout;
        [cl.min_w, cl.max_w, cl.min_h, cl.max_h]
    }
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, NodeKind::Frame, "Subject", 0.0, 0.0, 100.0, 100.0).unwrap();
    let node = doc.node_mut(id).unwrap();
    node.layout = Some(AutoLayout::default());
    node.child_layout.min_w = Some(80.0);
    node.child_layout.max_w = Some(150.0);
    node.child_layout.min_h = Some(60.0);
    node.child_layout.max_h = Some(170.0);
    let expected = [Some(80.0), Some(150.0), Some(60.0), Some(170.0)];

    let mut nested = doc.clone();
    let wrapper = nested.create(page, NodeKind::Frame, "Wrapper", 0.0, 0.0, 300.0, 300.0).unwrap();
    nested.node_mut(wrapper).unwrap().layout = Some(AutoLayout::default());
    nested.reparent(id, wrapper, None).unwrap();
    assert_eq!(limits(&nested), expected, "auto layout parent");
    nested.node_mut(wrapper).unwrap().layout = None;
    assert_eq!(limits(&nested), expected, "plain frame parent");
    assert_eq!(limits(&doc), expected, "page parent");
}

/// Link each instance's layers to its main's by position, as they are imported (the engine
/// links them by path after loading).
fn link(doc: &mut Document) {
    fn zip(doc: &mut Document, mine: NodeId, theirs: NodeId) {
        let pairs: Vec<(NodeId, NodeId)> = match (doc.node(mine), doc.node(theirs)) {
            (Some(m), Some(t)) => m.children.iter().copied().zip(t.children.iter().copied()).collect(),
            _ => return,
        };
        for (m, t) in pairs {
            if let Some(n) = doc.node_mut(m) {
                n.source.get_or_insert(t);
            }
            zip(doc, m, t);
        }
    }
    let insts: Vec<(NodeId, NodeId)> = doc
        .nodes()
        .filter_map(|n| match &n.kind {
            NodeKind::Instance { component, .. } => Some((n.id, *component)),
            _ => None,
        })
        .collect();
    for (i, c) in insts {
        zip(doc, i, c);
    }
}

/// Local only (`FIGCRAFT_FIG_SAMPLES`): each sample imported, exported and imported again comes
/// back the same, apart from what the export leaves out (shared style links, variables).
#[test]
fn local_samples_round_trip() {
    for p in super::tests::samples() {
        let bytes = std::fs::read(&p).unwrap();
        let (mut a, _) = import(&bytes, "sample").unwrap();
        link(&mut a);
        let (out, warnings) = export(&a, None).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        let (mut b, _) = import(&out, "sample").unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        for d in [&mut a, &mut b] {
            let ids: Vec<NodeId> = d.ids().collect();
            for id in ids {
                if let Some(n) = d.node_mut(id) {
                    n.styles = StyleRefs::default();
                    n.bound.clear();
                    n.var_modes.clear();
                }
            }
        }
        assert_same(&a, &b, &format!("{} (export warnings: {warnings:?})", p.display()));
    }
}

#[test]
fn a_glass_frost_is_written_as_it_draws() {
    // A frost saved before the 0–100 range (or not a number) is written at what it draws: 100, or
    // the default.
    for (frost, written) in [(12.0, 12.0), (500.0, Glass::MAX_FROST), (f64::NAN, Glass::default().frost)] {
        let mut doc = Document::new("glass");
        let page = doc.first_page().unwrap();
        let r = doc.create(page, NodeKind::Rectangle, "Pane", 0.0, 0.0, 24.0, 24.0).unwrap();
        doc.get_mut(r).unwrap().effects = vec![Effect { kind: EffectKind::Glass(Glass { frost, ..Glass::default() }), visible: true }];
        let (bytes, _) = export(&doc, None).unwrap();
        let archive = Archive::open(&bytes).unwrap();
        let (schema, message) = decode_canvas(&archive.canvas).unwrap();
        let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
        let pane = msg.get("nodeChanges").unwrap().list().iter().find(|nc| nc.get("name").and_then(Kv::str) == Some("Pane")).unwrap();
        let radius = pane.get("effects").unwrap().list()[0].get("radius").and_then(Kv::f64).unwrap();
        assert_eq!(radius, written, "frost {frost}");
    }
}

#[test]
fn a_vector_drawable_export_setting_is_written_as_svg_with_a_warning() {
    let mut doc = Document::new("vd");
    let page = doc.first_page().unwrap();
    let r = doc.create(page, NodeKind::Rectangle, "Icon", 0.0, 0.0, 24.0, 24.0).unwrap();
    doc.get_mut(r).unwrap().exports = vec![ExportSetting { format: ExportFormat::VectorDrawable, ..Default::default() }];
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert_eq!(warnings, ["Android Vector Drawable (XML) export settings were written as SVG"]);
    let (back, _) = import(&bytes, "x").unwrap();
    let icon = back.nodes().find(|n| n.name == "Icon").unwrap();
    assert_eq!(icon.exports.iter().map(|x| x.format).collect::<Vec<_>>(), [ExportFormat::Svg]);
}

#[test]
fn images_are_named_by_the_sha1_of_their_bytes() {
    // FIPS 180 test vectors.
    assert_eq!(export::sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    assert_eq!(export::sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    assert_eq!(export::sha1_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
    assert_eq!(export::sha1_hex(&vec![b'a'; 1_000_000]), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
    let (bytes, _) = export(&generate(3), None).unwrap();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap();
    let names: Vec<String> =
        z.file_names().map(|name| name.expect("ZIP member name")).filter(|n| n.starts_with("images/")).map(std::borrow::Cow::into_owned).collect();
    assert!(!names.is_empty());
    for name in names {
        let data = crate::read_member(&mut z, &name, 1 << 26).unwrap();
        assert_eq!(name.strip_prefix("images/"), Some(export::sha1_hex(&data).as_str()));
    }
    // Paints name the image by its 20 bytes.
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let mut hashes = 0;
    for nc in msg.get("nodeChanges").unwrap().list() {
        for p in nc.get("fillPaints").map(Kv::list).unwrap_or_default() {
            if let Some(h) = p.get("image").and_then(|i| i.get("hash")).and_then(Kv::bytes) {
                assert_eq!(h.len(), 20);
                hashes += 1;
            }
        }
    }
    assert!(hashes > 0);
}

#[test]
fn an_axis_without_a_maximum_size_is_written_as_infinite() {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, NodeKind::Frame, "Subject", 0.0, 0.0, 100.0, 100.0).unwrap();
    let node = doc.node_mut(id).unwrap();
    node.layout = Some(AutoLayout::default());
    node.child_layout.max_w = Some(1200.0);
    node.child_layout.min_h = Some(40.0);
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let nc = msg.get("nodeChanges").unwrap().list().iter().find(|n| n.get("name").and_then(Kv::str) == Some("Subject")).unwrap();
    let axes = |k: &str| {
        let v = nc.get(k).unwrap().get("value").unwrap();
        (v.get("x").cloned().unwrap(), v.get("y").cloned().unwrap())
    };
    assert_eq!(axes("maxSize"), (Kv::Float(1200.0), Kv::Float(f32::INFINITY)));
    assert_eq!(axes("minSize"), (Kv::Float(0.0), Kv::Float(40.0)));
    let (back, _) = import(&bytes, "File").unwrap();
    let cl = &back.nodes().find(|n| n.name == "Subject").unwrap().child_layout;
    assert_eq!([cl.min_w, cl.max_w, cl.min_h, cl.max_h], [None, Some(1200.0), Some(40.0), None]);
}

#[test]
fn compound_weights_are_spelt_the_way_font_families_name_their_faces() {
    assert_eq!(export::face_style("Libre Franklin", "Semi Bold"), "SemiBold");
    assert_eq!(export::face_style("Fira Sans", "SemiBold"), "SemiBold");
    assert_eq!(export::face_style("Roboto", "Extra Light Italic"), "ExtraLight Italic");
    assert_eq!(export::face_style("Roboto", "Bold"), "Bold");
    assert_eq!(export::face_style("Inter", "SemiBold"), "Semi Bold");
    assert_eq!(export::face_style("Inter Display", "Extra Bold"), "Extra Bold");
}

/// A component set whose variants share a text and a boolean property, its layers bound to them,
/// and an instance of the second variant with its own label.
fn set_with_properties() -> (Document, NodeId) {
    fn mirror(doc: &mut Document, src: NodeId, parent: NodeId) {
        let mut n = doc.node(src).unwrap().clone();
        let kids = std::mem::take(&mut n.children);
        n.id = doc.alloc_id();
        n.source = Some(src);
        let id = doc.insert(n, parent, None).unwrap();
        for k in kids {
            mirror(doc, k, id);
        }
    }
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let glyph = doc
        .create(
            page,
            NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
            "Glyph",
            400.0,
            0.0,
            16.0,
            16.0,
        )
        .unwrap();
    doc.create(glyph, NodeKind::Rectangle, "Shape", 0.0, 0.0, 16.0, 16.0).unwrap();
    let set = doc.create(page, NodeKind::ComponentSet { description: String::new() }, "Button", 0.0, 0.0, 300.0, 120.0).unwrap();
    let mut variants = Vec::new();
    for (i, name) in ["Size=Small", "Size=Large"].into_iter().enumerate() {
        let props = BTreeMap::from([
            ("Label".to_string(), PropDef::Text { default: "Button".into() }),
            ("Show icon".to_string(), PropDef::Boolean { default: true }),
        ]);
        let v = doc
            .create(set, NodeKind::Component { description: String::new(), props, prop_order: Vec::new() }, name, 0.0, 60.0 * i as f64, 120.0, 40.0)
            .unwrap();
        let label = doc.create(v, NodeKind::Text(TextData::new("Button").into()), "Label", 0.0, 0.0, 60.0, 20.0).unwrap();
        doc.node_mut(label).unwrap().prop_refs.insert("characters".into(), "Label".into());
        // The icon is an instance placed in the variant: like the editor's, its `source` is its
        // main, which the binding doesn't belong to.
        let icon = doc.create(v, NodeKind::Instance { component: glyph, props: BTreeMap::new() }, "Icon", 70.0, 0.0, 16.0, 16.0).unwrap();
        let n = doc.node_mut(icon).unwrap();
        n.source = Some(glyph);
        n.prop_refs.insert("visible".into(), "Show icon".into());
        variants.push(v);
    }
    let large = variants[1];
    let main = doc.node(large).unwrap().clone();
    let id = doc.alloc_id();
    let mut n = main.clone();
    let props = BTreeMap::from([("Label".to_string(), Value::String("Hi".into()))]);
    (n.id, n.kind, n.name, n.parent, n.source) = (id, NodeKind::Instance { component: large, props }, "Button".into(), None, None);
    n.children.clear();
    n.transform = Affine::translate((0.0, 200.0));
    doc.insert(n, page, None).unwrap();
    for k in main.children {
        mirror(&mut doc, k, id);
    }
    let kids = doc.node(id).unwrap().children.clone();
    for k in kids {
        let n = doc.node_mut(k).unwrap();
        if let NodeKind::Text(td) = &mut n.kind {
            td.characters = "Hi".into();
            td.runs.clear();
            n.overrides.insert("characters".into());
        }
    }
    (doc, id)
}

#[test]
fn set_properties_live_on_the_set_with_a_copy_per_variant() {
    let (doc, _) = set_with_properties();
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let changes = msg.get("nodeChanges").unwrap().list();
    let key = |g: &Kv| format!("{}:{}", g.get("sessionID").unwrap().f64().unwrap(), g.get("localID").unwrap().f64().unwrap());
    let named = |name: &str| changes.iter().filter(|n| n.get("name").and_then(Kv::str) == Some(name)).collect::<Vec<_>>();
    let id_of = |n: &Kv| key(n.get("guid").unwrap());
    let parent_of = |n: &Kv| key(n.get("parentIndex").unwrap().get("guid").unwrap());

    // The set: every definition, the variant property first, with its values in order.
    let set = named("Button").into_iter().find(|n| n.get("isStateGroup").is_some()).unwrap();
    let defs = set.get("componentPropDefs").unwrap().list();
    let def = |name: &str| defs.iter().find(|d| d.get("name").and_then(Kv::str) == Some(name)).unwrap();
    assert_eq!(def("Size").get("type").and_then(Kv::str), Some("VARIANT"));
    assert_eq!(def("Label").get("type").and_then(Kv::str), Some("TEXT"));
    assert_eq!(def("Show icon").get("type").and_then(Kv::str), Some("BOOL"));
    assert_eq!(defs.first().and_then(|d| d.get("name")).and_then(Kv::str), Some("Size"));
    for d in defs {
        assert!(d.get("varValue").is_some() && d.get("sortPosition").is_some(), "{d:?}");
    }
    let label_default = def("Label").get("varValue").unwrap().get("value").unwrap().get("textDataValue").unwrap();
    assert_eq!(label_default.get("characters").and_then(Kv::str), Some("Button"));
    assert_eq!(label_default.get("lines").map(|l| l.list().len()), Some(1));
    let orders = set.get("stateGroupPropertyValueOrders").unwrap().list();
    assert_eq!(orders.len(), 1);
    let values: Vec<&str> = orders[0].get("values").unwrap().list().iter().filter_map(Kv::str).collect();
    assert_eq!((orders[0].get("property").and_then(Kv::str), values), (Some("Size"), vec!["Small", "Large"]));

    // Each variant: its own copy of each definition and its variant value; its layers name the copy.
    let set_ids: BTreeMap<String, String> =
        defs.iter().map(|d| (key(d.get("id").unwrap()), d.get("name").and_then(Kv::str).unwrap().to_string())).collect();
    let mut copies = BTreeSet::new();
    let mut large_label = None;
    for (name, value) in [("Size=Small", "Small"), ("Size=Large", "Large")] {
        let v = named(name)[0];
        let mut own = BTreeMap::new();
        for d in v.get("componentPropDefs").unwrap().list() {
            let parent = set_ids.get(&key(d.get("parentPropDefId").unwrap())).unwrap().clone();
            assert!(copies.insert(key(d.get("id").unwrap())), "copies are the variant's own");
            own.insert(parent, key(d.get("id").unwrap()));
        }
        assert_eq!(own.keys().map(String::as_str).collect::<Vec<_>>(), ["Label", "Show icon"]);
        let specs = v.get("variantPropSpecs").unwrap().list();
        assert_eq!(set_ids.get(&key(specs[0].get("propDefId").unwrap())).map(String::as_str), Some("Size"));
        assert_eq!(specs[0].get("value").and_then(Kv::str), Some(value));
        for (layer, prop, field) in [("Label", "Label", "TEXT_DATA"), ("Icon", "Show icon", "VISIBLE")] {
            let l = named(layer).into_iter().find(|l| parent_of(l) == id_of(v)).unwrap();
            let r = &l.get("componentPropRefs").unwrap().list()[0];
            assert_eq!((key(r.get("defID").unwrap()), r.get("componentPropNodeField").and_then(Kv::str)), (own[prop].clone(), Some(field)));
            let entry = &l.get("parameterConsumptionMap").unwrap().get("entries").unwrap().list()[0];
            let def_id = entry.get("variableData").unwrap().get("value").unwrap().get("propRefValue").unwrap().get("defId").unwrap();
            assert_eq!(key(def_id), own[prop]);
        }
        if value == "Large" {
            large_label = Some(own["Label"].clone());
        }
    }

    // The instance names the large variant's copy, with the value as variable data too.
    let inst = named("Button").into_iter().find(|n| n.get("type").and_then(Kv::str) == Some("INSTANCE")).unwrap();
    let a = &inst.get("componentPropAssignments").unwrap().list()[0];
    assert_eq!(Some(key(a.get("defID").unwrap())), large_label);
    let chars = a.get("varValue").unwrap().get("value").unwrap().get("textDataValue").unwrap().get("characters");
    assert_eq!(chars.and_then(Kv::str), Some("Hi"));
}

#[test]
fn set_properties_round_trip() {
    let (doc, inst) = set_with_properties();
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, _) = import(&bytes, "File").unwrap();
    for name in ["Size=Small", "Size=Large"] {
        let v = back.nodes().find(|n| n.name == name).unwrap();
        let NodeKind::Component { props, .. } = &v.kind else { panic!("{name} is a component") };
        assert_eq!(props.get("Label"), Some(&PropDef::Text { default: "Button".into() }), "{name}");
        assert_eq!(props.get("Show icon"), Some(&PropDef::Boolean { default: true }), "{name}");
        let label = v.children.iter().filter_map(|c| back.node(*c)).find(|c| c.name == "Label").unwrap();
        assert_eq!(label.prop_refs.get("characters").map(String::as_str), Some("Label"));
    }
    let name = &doc.node(inst).unwrap().name;
    let i = back.nodes().find(|n| &n.name == name && matches!(n.kind, NodeKind::Instance { .. })).unwrap();
    let NodeKind::Instance { props, .. } = &i.kind else { panic!() };
    assert_eq!(props.get("Label"), Some(&Value::String("Hi".into())));
}

/// #3651: components and sets are offered when the file is published as a library (a reader
/// keeps one without the flags out of it), except those whose name keeps them out.
#[test]
fn components_and_sets_are_published_unless_their_name_hides_them() {
    let (mut doc, _) = set_with_properties();
    let page = doc.first_page().unwrap();
    let comp = || NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() };
    doc.create(page, comp(), ".Private", 0.0, 400.0, 20.0, 20.0).unwrap();
    doc.create(page, comp(), "_Internal", 40.0, 400.0, 20.0, 20.0).unwrap();
    let (bytes, _) = export(&doc, None).unwrap();
    let (schema, message) = decode_canvas(&Archive::open(&bytes).unwrap().canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let changes = msg.get("nodeChanges").unwrap().list();
    let assets: Vec<&Kv> = changes.iter().filter(|n| n.get("type").and_then(Kv::str) == Some("SYMBOL") || n.get("isStateGroup").is_some()).collect();
    // The set, its two variants, the glyph and the two hidden ones.
    assert_eq!(assets.len(), 6);
    for n in assets {
        let name = n.get("name").and_then(Kv::str).unwrap();
        let shown = !name.starts_with(['.', '_']);
        for field in ["isPublishable", "isSymbolPublishable"] {
            assert_eq!(n.get(field), Some(&Kv::Bool(shown)), "{name}.{field}");
        }
    }
    // Instances and plain layers say nothing about publishing.
    for n in changes.iter().filter(|n| n.get("type").and_then(Kv::str) != Some("SYMBOL") && n.get("isStateGroup").is_none()) {
        assert!(n.get("isPublishable").is_none() && n.get("isSymbolPublishable").is_none(), "{n:?}");
    }
}

/// #2045: an instance layer bound to a property and then edited directly (the editor keeps the
/// edit over the property's value) opens again as it was shown, not with the older value.
#[test]
fn edited_layers_bound_to_a_property_round_trip() {
    let (mut doc, inst) = set_with_properties();
    // A second text bound to the same property, on the main and (following it) on the instance.
    let large = doc.nodes().find(|n| n.name == "Size=Large").unwrap().id;
    let caption = doc.create(large, NodeKind::Text(TextData::new("Button").into()), "Caption", 0.0, 20.0, 60.0, 20.0).unwrap();
    doc.node_mut(caption).unwrap().prop_refs.insert("characters".into(), "Label".into());
    let mut copy = doc.node(caption).unwrap().clone();
    (copy.id, copy.source, copy.parent) = (doc.alloc_id(), Some(caption), None);
    if let NodeKind::Text(td) = &mut copy.kind {
        td.characters = "Hi".into();
        td.runs.clear();
    }
    doc.insert(copy, inst, None).unwrap();
    // Only one of the two is edited directly; the icon is hidden though its property shows it.
    let kids = doc.node(inst).unwrap().children.clone();
    for k in kids {
        let n = doc.node_mut(k).unwrap();
        match &mut n.kind {
            NodeKind::Text(td) if n.name == "Label" => td.characters = "Edited".into(),
            NodeKind::Instance { .. } => {
                n.visible = false;
                n.overrides.insert("visible".into());
            }
            _ => {}
        }
    }
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, _) = import(&bytes, "File").unwrap();
    let i = back.nodes().find(|n| n.name == "Button" && matches!(n.kind, NodeKind::Instance { .. })).unwrap();
    let layer = |name: &str| i.children.iter().filter_map(|c| back.node(*c)).find(|c| c.name == name).unwrap();
    assert_eq!(layer("Label").kind.text().map(|t| t.characters.as_str()), Some("Edited"));
    assert_eq!(layer("Caption").kind.text().map(|t| t.characters.as_str()), Some("Hi"));
    assert!(!layer("Icon").visible);
    // Only the edited layers come back unbound, so the editor finds them edited.
    assert!(!layer("Label").prop_refs.contains_key("characters") && layer("Caption").prop_refs.contains_key("characters"));
    // The instance's own value is the one it had: the edit is the layer's, not the property's.
    let NodeKind::Instance { props, .. } = &i.kind else { panic!() };
    assert_eq!(props.get("Label"), Some(&Value::String("Hi".into())));
}

#[test]
fn an_instance_without_its_mains_maximum_size_overrides_it_with_infinity() {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let main = doc
        .create(
            page,
            NodeKind::Component { description: String::new(), props: BTreeMap::new(), prop_order: Vec::new() },
            "Box",
            0.0,
            0.0,
            100.0,
            40.0,
        )
        .unwrap();
    doc.node_mut(main).unwrap().child_layout.max_w = Some(300.0);
    doc.create(page, NodeKind::Instance { component: main, props: BTreeMap::new() }, "Box", 0.0, 100.0, 100.0, 40.0).unwrap();
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let inst = msg.get("nodeChanges").unwrap().list().iter().find(|n| n.get("type").and_then(Kv::str) == Some("INSTANCE")).unwrap();
    let overrides = inst.get("symbolData").unwrap().get("symbolOverrides").unwrap().list();
    let max = overrides.iter().find_map(|o| o.get("maxSize")).unwrap().get("value").unwrap();
    assert_eq!((max.get("x"), max.get("y")), (Some(&Kv::Float(f32::INFINITY)), Some(&Kv::Float(f32::INFINITY))));
}

#[test]
fn grid_track_sizes_are_written_and_read_back() {
    let mut doc = Document::new("File");
    let page = doc.first_page().unwrap();
    let id = doc.create(page, NodeKind::Frame, "Row", 0.0, 0.0, 720.0, 70.0).unwrap();
    let columns = vec![GridTrack::fixed(320.0), GridTrack::hug(), GridTrack { sizing: Sizing::Fill, value: 2.0 }, GridTrack::fixed(34.0)];
    doc.node_mut(id).unwrap().layout = Some(AutoLayout {
        mode: LayoutMode::Grid,
        grid_columns: 4,
        grid_rows: 1,
        column_tracks: columns.clone(),
        row_tracks: vec![GridTrack::fixed(69.0)],
        ..AutoLayout::default()
    });
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let row = msg.get("nodeChanges").unwrap().list().iter().find(|n| n.get("name").and_then(Kv::str) == Some("Row")).unwrap();
    let key = |g: &Kv| format!("{}:{}", g.get("sessionID").unwrap().f64().unwrap(), g.get("localID").unwrap().f64().unwrap());
    let order: Vec<String> = row.get("gridColumns").unwrap().get("entries").unwrap().list().iter().map(|e| key(e.get("id").unwrap())).collect();
    let sizes = row.get("gridColumnsSizing").unwrap().get("entries").unwrap().list();
    let written: Vec<(String, f64)> = order
        .iter()
        .map(|id| {
            let size = sizes.iter().find(|e| key(e.get("id").unwrap()) == *id).unwrap().get("trackSize").unwrap();
            let (min, max) = (size.get("minSizing").unwrap(), size.get("maxSizing").unwrap());
            assert_eq!(min, max);
            (min.get("type").and_then(Kv::str).unwrap().to_string(), min.get("value").unwrap().f64().unwrap())
        })
        .collect();
    let types: Vec<(&str, f64)> = written.iter().map(|(t, v)| (t.as_str(), *v)).collect();
    assert_eq!(types, [("FIXED", 320.0), ("HUG", 0.0), ("FLEX", 2.0), ("FIXED", 34.0)]);
    let (back, _) = import(&bytes, "File").unwrap();
    let l = back.nodes().find(|n| n.name == "Row").unwrap().layout.clone().unwrap();
    assert_eq!(l.column_tracks, columns);
    assert_eq!(l.row_tracks, vec![GridTrack::fixed(69.0)]);
}

#[test]
fn variants_that_disagree_on_a_default_are_a_warning() {
    let (mut doc, _) = set_with_properties();
    let large = doc.nodes().find(|n| n.name == "Size=Large").unwrap().id;
    if let NodeKind::Component { props, .. } = &mut doc.node_mut(large).unwrap().kind {
        props.insert("Label".into(), PropDef::Text { default: "Large".into() });
    }
    let (_, warnings) = export(&doc, None).unwrap();
    assert!(warnings.iter().any(|w| w.contains("different defaults")), "{warnings:?}");
}

#[test]
fn a_name_used_with_two_types_in_a_set_writes_both_definitions() {
    let (mut doc, _) = set_with_properties();
    let large = doc.nodes().find(|n| n.name == "Size=Large").unwrap().id;
    if let NodeKind::Component { props, .. } = &mut doc.node_mut(large).unwrap().kind {
        props.insert("Label".into(), PropDef::Boolean { default: true });
    }
    let (bytes, _) = export(&doc, None).unwrap();
    let archive = Archive::open(&bytes).unwrap();
    let (schema, message) = decode_canvas(&archive.canvas).unwrap();
    let msg = schema.decode_message(schema.find("Message").unwrap(), &message).unwrap();
    let changes = msg.get("nodeChanges").unwrap().list();
    let key = |g: &Kv| format!("{}:{}", g.get("sessionID").unwrap().f64().unwrap(), g.get("localID").unwrap().f64().unwrap());
    let set = changes.iter().find(|n| n.get("isStateGroup").is_some()).unwrap();
    let written: BTreeSet<String> = set.get("componentPropDefs").unwrap().list().iter().map(|d| key(d.get("id").unwrap())).collect();
    let labels: Vec<&str> = set
        .get("componentPropDefs")
        .unwrap()
        .list()
        .iter()
        .filter(|d| d.get("name").and_then(Kv::str) == Some("Label"))
        .filter_map(|d| d.get("type").and_then(Kv::str))
        .collect();
    assert_eq!(labels.len(), 2, "{labels:?}");
    // Every variant copy names a definition the set holds.
    for v in changes.iter().filter(|n| n.get("variantPropSpecs").is_some()) {
        for d in v.get("componentPropDefs").unwrap().list() {
            assert!(written.contains(&key(d.get("parentPropDefId").unwrap())));
        }
    }
}

/// A whole ellipse that starts anywhere round comes back whole: the file holds its start and end
/// angles as 32-bit floats, and their difference falls a hair short of a turn as often as not.
#[test]
fn a_whole_ellipse_starting_anywhere_comes_back_whole() {
    let tau = std::f64::consts::TAU;
    for start in [0.3, 2.0, -std::f64::consts::FRAC_PI_2, std::f64::consts::PI, 100.25] {
        for sweep in [tau, -tau] {
            let mut doc = Document::new("whole");
            let page = doc.first_page().unwrap();
            doc.create(page, NodeKind::Ellipse { start, sweep, inner: 0.0 }, "Ellipse", 0.0, 0.0, 100.0, 100.0).unwrap();
            let (bytes, _) = export(&doc, None).unwrap();
            let (back, _) = import(&bytes, "x").unwrap();
            let kinds: Vec<NodeKind> =
                back.ids().filter_map(|id| back.node(id)).map(|n| n.kind.clone()).filter(|k| matches!(k, NodeKind::Ellipse { .. })).collect();
            assert!(matches!(kinds.as_slice(), [NodeKind::Ellipse { sweep: s, .. }] if *s == sweep), "start {start}, sweep {sweep}: {kinds:?}");
        }
    }
}

#[test]
fn text_with_thousands_of_distinct_styles_exports_in_linear_time() {
    // The style table used to be searched end to end for every span (quadratic in distinct styles).
    let mut doc = Document::new("styles");
    let p = doc.first_page().unwrap();
    let mut td = TextData::new("x".repeat(20_000));
    td.runs = (0..20_000)
        .map(|i| StyleRun { start: i, end: i + 1, style: TextStyle { font_size: 8.0 + i as f64 / 100.0, ..TextStyle::default() } })
        .collect();
    doc.create(p, NodeKind::Text(td.into()), "T", 0.0, 0.0, 100.0, 100.0).unwrap();
    let start = std::time::Instant::now();
    let (bytes, _) = export(&doc, None).unwrap();
    assert!(!bytes.is_empty());
    assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
}

/// An ellipse whose start has gone round many times (a start typed in degrees past a few hundred
/// turns) comes back drawn the same: the same sweep, and a start the same way round.
#[test]
fn an_ellipse_starting_many_turns_round_comes_back_the_same() {
    let tau = std::f64::consts::TAU;
    // Not all of them hold exactly as 32-bit floats, the way a start typed in degrees doesn't.
    for start in [999.0, 1500.0, -5000.0, 1e6, 1e6 + 0.1, 1234.567] {
        for sweep in [tau, -tau, 1.0, -2.5, 1.3, tau - 0.1] {
            let mut doc = Document::new("turns");
            let page = doc.first_page().unwrap();
            doc.create(page, NodeKind::Ellipse { start, sweep, inner: 0.0 }, "Ellipse", 0.0, 0.0, 100.0, 100.0).unwrap();
            let (bytes, _) = export(&doc, None).unwrap();
            let (back, _) = import(&bytes, "x").unwrap();
            let kinds: Vec<NodeKind> =
                back.ids().filter_map(|id| back.node(id)).map(|n| n.kind.clone()).filter(|k| matches!(k, NodeKind::Ellipse { .. })).collect();
            let Some(NodeKind::Ellipse { start: s, sweep: w, .. }) = kinds.first() else { panic!("start {start}: no ellipse") };
            // Where the arc starts, the same way round (as close as a 32-bit angle holds it).
            let off = (s - start).rem_euclid(tau);
            assert!(off.min(tau - off) < 1e-5, "start {start}, sweep {sweep}: came back starting at {s}");
            assert!((w - sweep).abs() < 1e-5, "start {start}, sweep {sweep}: came back sweeping {w}");
        }
    }
}

/// Video triggers and every video action are written as the media triggers and the media runtime
/// action, with their times, and come back the same without a warning.
#[test]
fn video_triggers_and_actions_round_trip() {
    use figcraft_doc::proto::VideoOp;
    let mut doc = Document::new("Videos");
    let page = doc.first_page().unwrap();
    let (video, _, _) = crate::add_image(&mut doc, crate::video::test_clip(&[40, 200, 120]).unwrap()).unwrap();
    let clip = doc.create(page, NodeKind::Rectangle, "Clip", 0.0, 0.0, 64.0, 64.0).unwrap();
    let other = doc.create(page, NodeKind::Rectangle, "Other", 100.0, 0.0, 64.0, 64.0).unwrap();
    for id in [clip, other] {
        doc.node_mut(id).unwrap().fills = vec![Paint::image(video.clone(), ImageScaleMode::Fill)];
    }
    let v = |dest, op, secs| Action::Video { dest, op, secs };
    let actions = vec![
        v(clip, VideoOp::Play, 0.0),
        v(other, VideoOp::Pause, 0.0),
        v(other, VideoOp::PlayPause, 0.0),
        v(other, VideoOp::Mute, 0.0),
        v(other, VideoOp::Unmute, 0.0),
        v(other, VideoOp::MuteUnmute, 0.0),
        v(other, VideoOp::SkipForward, 5.0),
        v(other, VideoOp::SkipBackward, 2.5),
        v(clip, VideoOp::SkipTo, 0.1),
    ];
    let it = |trigger, actions| Interaction {
        trigger,
        actions,
        transition: Transition::Instant,
        duration_ms: 300,
        easing: Easing::EaseOut,
        delay_ms: 0,
        bound: Default::default(),
    };
    doc.node_mut(clip).unwrap().interactions = vec![
        it(Trigger::AfterVideoEnds, vec![v(other, VideoOp::Play, 0.0)]),
        it(Trigger::VideoTime { secs: 0.2 }, vec![v(clip, VideoOp::Pause, 0.0)]),
        it(Trigger::VideoTime { secs: 75.25 }, vec![v(other, VideoOp::SkipTo, 12.125)]),
        it(Trigger::OnClick, actions.clone()),
    ];
    let (bytes, warnings) = export(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, warnings) = import(&bytes, "Videos").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_same(&doc, &back, "video interactions");
    let id = |name: &str| back.nodes().find(|n| n.name == name).unwrap().id;
    let (clip_back, other_back) = (id("Clip"), id("Other"));
    let its = &back.node(clip_back).unwrap().interactions;
    let triggers: Vec<Trigger> = its.iter().map(|i| i.trigger.clone()).collect();
    assert_eq!(triggers, [Trigger::AfterVideoEnds, Trigger::VideoTime { secs: 0.2 }, Trigger::VideoTime { secs: 75.25 }, Trigger::OnClick]);
    let relink = |a: &Action| match a {
        Action::Video { dest, op, secs } => v(if *dest == clip { clip_back } else { other_back }, *op, *secs),
        a => a.clone(),
    };
    assert_eq!(its[2].actions, [v(other_back, VideoOp::SkipTo, 12.125)]);
    assert_eq!(its[3].actions, actions.iter().map(relink).collect::<Vec<_>>());
}
