//! The Motion timeline as a Lottie (Bodymovin JSON) animation.
//!
//! One layer per drawn layer under the exported node, the node itself included: rectangles,
//! ellipses, vectors, polygons, stars, lines and frames become shape layers (`ty: 4`) with their
//! outline, solid fills and solid strokes; groups become null layers (`ty: 3`). Layers keep their
//! nesting through `parent`. Position, scale, rotation and opacity go to each layer's transform,
//! corner radius to a rectangle's `r` and the first solid fill's colour to that fill's `c`, keyed at
//! the keyframe times; a spring segment, and a property a clip drives, are sampled at every frame.
//! What Lottie cannot carry here is left out and named in the warnings.

use figcraft_color::{Paint, PaintKind};
use figcraft_doc::anim::motion::{self, AnimProperty, AnimValue, Ease, TimelineSettings};
use figcraft_doc::{Document, Node, NodeId, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, WindingRule, geometry};
use figcraft_geom::kurbo::{PathEl, Point};
use figcraft_geom::{BezPath, Vec2};
use serde_json::{Value, json};
use std::cell::Cell;

/// The most keyframes sampled at every frame (springs, clips, inherited fades) in one export, so
/// a long timeline with many layers stays a file a player can load.
const MAX_SAMPLES: usize = 250_000;

/// The animated properties the export carries; the others are left out with a warning.
const CARRIED: [AnimProperty; 6] =
    [AnimProperty::Position, AnimProperty::Scale, AnimProperty::Rotation, AnimProperty::Opacity, AnimProperty::CornerRadius, AnimProperty::FillColor];

/// The Lottie document of `root`'s animation on a timeline of `settings`, and what was left out.
pub(super) fn lottie(doc: &Document, root: NodeId, settings: TimelineSettings) -> (Value, Vec<String>) {
    write(doc, root, settings, MAX_SAMPLES)
}

/// [`lottie`], sampling at most `budget` keyframes past each sampled property's first frame.
fn write(doc: &Document, root: NodeId, settings: TimelineSettings, budget: usize) -> (Value, Vec<String>) {
    let fps = settings.fps as f64;
    let op = settings.duration_ms as f64 * fps / 1000.0;
    let mut w = Writer { doc, fps, op, root, layers: Vec::new(), warnings: Vec::new(), fading: Vec::new(), samples: Cell::new(budget) };
    w.layer(root, None);
    if w.samples.get() == 0 {
        w.warnings
            .push(format!("the animation has more than {budget} sampled keyframes: later springs, clips and fades hold their last sampled value"));
    }
    let (width, height) = doc.node(root).map_or((0.0, 0.0), |n| (n.width, n.height));
    // Lottie lists layers top first; they were collected in paint order.
    w.layers.reverse();
    let name = doc.node(root).map_or("", |n| n.name.as_str());
    let out = json!({
        "v": "5.7.0",
        "fr": settings.fps,
        "ip": 0,
        "op": op,
        "w": width.ceil().max(1.0) as u64,
        "h": height.ceil().max(1.0) as u64,
        "nm": name,
        "ddd": 0,
        "assets": [],
        "layers": w.layers,
    });
    (out, w.warnings)
}

struct Writer<'a> {
    doc: &'a Document,
    fps: f64,
    op: f64,
    root: NodeId,
    layers: Vec<Value>,
    warnings: Vec<String>,
    /// The frames and groups around the layer being written whose opacity is not a still 100%:
    /// Lottie's parenting does not pass opacity on, so each layer multiplies theirs into its own.
    fading: Vec<NodeId>,
    /// Sampled keyframes left of [`MAX_SAMPLES`].
    samples: Cell<usize>,
}

impl Writer<'_> {
    /// Writes `id` and the layers inside it, in paint order, below layer `parent`.
    fn layer(&mut self, id: NodeId, parent: Option<usize>) {
        let doc = self.doc;
        let Some(n) = doc.node(id).filter(|n| n.visible) else { return };
        let name = &n.name;
        let ty = match &n.kind {
            NodeKind::Text(_) => return self.warn(name, "text layers are left out (fonts are not embedded)"),
            NodeKind::BooleanOp { .. } => return self.warn(name, "boolean groups are left out"),
            NodeKind::Page { .. } | NodeKind::Slice => return,
            _ if n.is_mask => return self.warn(name, "masks are left out"),
            NodeKind::Group => 3,
            _ => 4,
        };
        if n.effects.iter().any(|e| e.visible) {
            self.warn(name, "effects are left out");
        }
        for t in n.motion.tracks.iter().filter(|t| t.visible && !CARRIED.contains(&t.property)) {
            self.warn(name, &format!("its {} animation is left out", t.property.name()));
        }
        if ty == 4 && n.motion.animates(AnimProperty::CornerRadius) && !rect_shape(n) {
            self.warn(name, "its Corner radius animation is left out (only round corners of a rectangle or frame animate)");
        }
        if n.motion.clips.iter().any(|c| c.visible && !c.kind.properties().iter().all(|p| CARRIED.contains(p))) {
            self.warn(name, "its resize animation is left out");
        }
        let has_children = n.children.iter().any(|c| doc.node(*c).is_some_and(|c| c.visible));
        let fades = has_children && (n.opacity < 1.0 || n.motion.animates(AnimProperty::Opacity));
        if fades {
            self.warn(name, "the layers inside it fade one by one, so where they overlap they show through each other");
        }
        let ind = self.layers.len() + 1;
        let mut layer = json!({
            "ddd": 0,
            "ind": ind,
            "ty": ty,
            "nm": name,
            "sr": 1,
            "ks": self.transform(n),
            "ao": 0,
            "ip": 0,
            "op": self.op,
            "st": 0,
            "bm": 0,
        });
        if ty == 4 {
            layer["shapes"] = Value::Array(self.shapes(n));
        }
        if let Some(p) = parent {
            layer["parent"] = json!(p);
        }
        self.layers.push(layer);
        if fades {
            self.fading.push(id);
        }
        for c in &n.children {
            self.layer(*c, Some(ind));
        }
        if fades {
            self.fading.pop();
        }
    }

    fn warn(&mut self, name: &str, what: &str) {
        self.warnings.push(format!("{name}: {what}"));
    }

    /// The layer's `ks`: about its centre, in its parent's space (the exported node's own top-left
    /// is the composition's origin).
    fn transform(&self, n: &Node) -> Value {
        let h = Vec2::new(n.width / 2.0, n.height / 2.0);
        let origin = if n.id == self.root { motion::base_position(n) } else { Vec2::ZERO };
        let c = n.transform.as_coeffs();
        // The layer's own transform as its rotation (its first column's) times a scale: the first
        // column's length across, and the rest of the determinant down (negative when mirrored).
        // Motion's scale multiplies it. Skew is not carried.
        let sx = c[0].hypot(c[1]);
        let sy = if sx > 0.0 { (c[0] * c[3] - c[1] * c[2]) / sx } else { c[2].hypot(c[3]) };
        json!({
            "a": {"a": 0, "k": [h.x, h.y, 0.0]},
            "p": self.property(n, AnimProperty::Position, |v| vec![v[0] - origin.x + h.x, v[1] - origin.y + h.y, 0.0]),
            "s": self.property(n, AnimProperty::Scale, |v| vec![v[0] * sx * 100.0, v[1] * sy * 100.0, 100.0]),
            // Lottie turns clockwise; a layer's rotation is counter-clockwise.
            "r": self.property(n, AnimProperty::Rotation, |v| vec![-v[0]]),
            "o": self.opacity(n),
        })
    }

    /// The layer's opacity times that of the frames and groups around it: keyed where any of them
    /// animates it (sampled at every frame), else the layer's own scaled by theirs.
    fn opacity(&self, n: &Node) -> Value {
        let around: Vec<&Node> = self.fading.iter().filter_map(|id| self.doc.node(*id)).collect();
        if !around.iter().any(|a| a.motion.animates(AnimProperty::Opacity)) {
            let k: f64 = around.iter().map(|a| wide(a.opacity)).product();
            return self.property(n, AnimProperty::Opacity, |v| vec![v[0] * k * 100.0]);
        }
        let at = |x: &Node, t: f64| motion::value_at(x, AnimProperty::Opacity, t).map_or(1.0, |v| numbers(v)[0]);
        let keys: Vec<Value> = self
            .frames()
            .map(|f| {
                let t = f * 1000.0 / self.fps;
                key(f, vec![around.iter().map(|a| at(a, t)).product::<f64>() * at(n, t) * 100.0], Ease::Linear)
            })
            .collect();
        if keys.len() > 1 { json!({"a": 1, "k": keys}) } else { json!({"a": 0, "k": keys.first().map_or(json!(0), |k| k["s"][0].clone())}) }
    }

    /// Every frame of the composition, from 0 to the end, while the sampling budget lasts. Frame 0
    /// always comes, so a property sampled past the budget holds its first value instead of none.
    fn frames(&self) -> impl Iterator<Item = f64> + '_ {
        std::iter::once(0.0).chain((1..=self.op.ceil() as u64).map(|f| f as f64).take_while(|_| self.take_sample()))
    }

    /// Spends one sampled keyframe of the budget; `false` once it is gone.
    fn take_sample(&self) -> bool {
        let left = self.samples.get();
        self.samples.set(left.saturating_sub(1));
        left > 0
    }

    /// The outline, then the strokes and the fills, each list top first (Lottie draws an earlier
    /// shape item over a later one). Where the strokes follow other geometry than the fills (a
    /// vector's open segments, a line), each goes in a group of its own, the strokes' on top.
    fn shapes(&mut self, n: &Node) -> Vec<Value> {
        let mut strokes = Vec::new();
        for p in n.strokes.iter().rev().filter(|p| p.visible) {
            if let Some(color) = self.paint(n, p, None) {
                strokes.push(self.stroke(n, color));
            }
        }
        let outline = self.outline(n);
        let stroked = match n.kind {
            NodeKind::Vector { .. } => geometry::stroke_geometry(n).map(|p| paths(&p)).unwrap_or_default(),
            _ => outline.clone(),
        };
        if let NodeKind::Vector { network } = &n.kind
            && network.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some())
        {
            // Regions with paints or a paint frame of their own, as the renderer draws them: each
            // region in a group with its paints (or the layer's) and its own fill rule, later
            // regions on top.
            let net = geometry::drawn_network(network, n.corners.smoothing);
            let mut out = Vec::new();
            if !stroked.is_empty() && !strokes.is_empty() {
                out.push(group(stroked, strokes));
            }
            for (i, region) in net.regions.iter().enumerate().rev() {
                let fills = self.fills(n, region.fills.as_deref(), fill_rule(region.winding));
                if let Some(path) = net.region_path(i).filter(|_| !fills.is_empty()) {
                    out.push(group(paths(&path), fills));
                }
            }
            return out;
        }
        let even_odd = matches!(&n.kind, NodeKind::Vector { network } if network.regions.iter().any(|r| r.winding == WindingRule::EvenOdd));
        let fills = self.fills(n, None, fill_rule(if even_odd { WindingRule::EvenOdd } else { WindingRule::NonZero }));
        let filled = if geometry::is_closed(n) { outline } else { Vec::new() };
        if stroked == filled {
            return [filled, strokes, fills].concat();
        }
        [(stroked, strokes), (filled, fills)]
            .into_iter()
            .filter(|(geo, paints)| !geo.is_empty() && !paints.is_empty())
            .map(|(geo, paints)| group(geo, paints))
            .collect()
    }

    /// Fill items, top first, for `own` paints (a vector region's) or, without them, the layer's,
    /// whose first solid fill takes the layer's animated fill colour. `rule`: Lottie's fill rule.
    fn fills(&mut self, n: &Node, own: Option<&[Paint]>, rule: u8) -> Vec<Value> {
        let paints = own.unwrap_or(&n.fills);
        let first_solid = own.is_none().then(|| paints.iter().position(|p| matches!(p.kind, PaintKind::Solid { .. }))).flatten();
        let mut out = Vec::new();
        for (i, p) in paints.iter().enumerate().rev().filter(|(_, p)| p.visible) {
            if let Some((c, o)) = self.paint(n, p, (first_solid == Some(i)).then_some(AnimProperty::FillColor)) {
                out.push(json!({"ty": "fl", "c": c, "o": o, "r": rule}));
            }
        }
        out
    }

    /// A solid paint's colour and opacity (`animated`: the property that animates its colour);
    /// `None`, with a warning, for the paints Lottie cannot carry here.
    fn paint(&mut self, n: &Node, p: &Paint, animated: Option<AnimProperty>) -> Option<(Value, Value)> {
        let color = match &p.kind {
            PaintKind::Solid { color } => *color,
            PaintKind::Gradient(_) => {
                self.warn(&n.name, "gradients are left out");
                return None;
            }
            PaintKind::Image(_) | PaintKind::Pattern(_) => {
                self.warn(&n.name, "images are left out");
                return None;
            }
        };
        let paint_opacity = wide(p.opacity) * 100.0;
        Some(match animated {
            Some(prop) => (self.property(n, prop, |c| c[..3].to_vec()), self.property(n, prop, |c| vec![c[3] * paint_opacity])),
            None => (json!({"a": 0, "k": [wide(color.r), wide(color.g), wide(color.b)]}), json!({"a": 0, "k": wide(color.a) * paint_opacity})),
        })
    }

    fn stroke(&mut self, n: &Node, (c, o): (Value, Value)) -> Value {
        let s = &n.stroke;
        if s.align != StrokeAlign::Center {
            self.warn(&n.name, "its stroke is drawn centred on the outline");
        }
        let cap = match s.cap_start {
            StrokeCap::Round => 2,
            StrokeCap::Square => 3,
            _ => 1,
        };
        let join = match s.join {
            StrokeJoin::Miter => 1,
            StrokeJoin::Round => 2,
            StrokeJoin::Bevel => 3,
        };
        let mut st = json!({"ty": "st", "c": c, "o": o, "w": {"a": 0, "k": s.weight}, "lc": cap, "lj": join, "ml": s.miter_limit});
        if !s.dashes.is_empty() {
            let dashes = s.dashes.iter().enumerate().map(|(i, v)| json!({"n": if i % 2 == 0 { "d" } else { "g" }, "v": {"a": 0, "k": v}}));
            st["d"] = Value::Array(dashes.chain([json!({"n": "o", "v": {"a": 0, "k": 0}})]).collect());
        }
        st
    }

    /// The layer's outline: a rectangle shape (`rc`) where [`rect_shape`] says so, else its path.
    fn outline(&self, n: &Node) -> Vec<Value> {
        if rect_shape(n) {
            let (w, h) = (n.width, n.height);
            return vec![json!({
                "ty": "rc",
                "d": 1,
                "p": {"a": 0, "k": [w / 2.0, h / 2.0]},
                "s": {"a": 0, "k": [w, h]},
                "r": self.property(n, AnimProperty::CornerRadius, |v| vec![v[0]]),
            })];
        }
        geometry::shape_path(n).map(|p| paths(&p)).unwrap_or_default()
    }

    /// A Lottie property: keyed (`a: 1`) where the layer animates `prop`, else its static value,
    /// each value through `map`.
    fn property(&self, n: &Node, prop: AnimProperty, map: impl Fn(Vec<f64>) -> Vec<f64>) -> Value {
        let value = |v: AnimValue| map(numbers(v));
        let frame = |ms: f64| ms * self.fps / 1000.0;
        let ms = |f: f64| f * 1000.0 / self.fps;
        let mut keys = Vec::new();
        let clipped = n.motion.clips.iter().any(|c| c.visible && c.kind.properties().contains(&prop));
        if clipped {
            // A clip adds to the keyframes: the result, at every frame.
            for f in self.frames() {
                if let Some(v) = motion::value_at(n, prop, ms(f)) {
                    keys.push(key(f, value(v), Ease::Linear));
                }
            }
        } else if let Some(t) = n.motion.track(prop).filter(|t| t.visible) {
            'keys: for (i, k) in t.keys.iter().enumerate() {
                let at = frame(k.time_ms as f64);
                keys.push(key(at, value(k.value), k.easing));
                // A spring has no bezier: its segment is sampled at the frames inside it.
                if let (Some(next), true) = (t.keys.get(i + 1), k.easing.is_spring()) {
                    // Only the frames the composition plays: a key far past the end costs nothing.
                    let end = frame(next.time_ms as f64).min(self.op.ceil() + 1.0);
                    let mut f = at.floor() + 1.0;
                    while f < end {
                        // Out of budget: the track ends on its last sample, which then holds.
                        if !self.take_sample() {
                            break 'keys;
                        }
                        if let Some(v) = t.value_at(ms(f)) {
                            keys.push(key(f, value(v), Ease::Linear));
                        }
                        f += 1.0;
                    }
                }
            }
        }
        if keys.len() > 1 {
            return json!({"a": 1, "k": keys});
        }
        let still = keys.pop().map(|k| k["s"].clone()).or_else(|| motion::base_value(n, prop).map(|v| json!(value(v))));
        match still {
            Some(Value::Array(v)) if v.len() == 1 => json!({"a": 0, "k": v[0]}),
            Some(v) => json!({"a": 0, "k": v}),
            None => json!({"a": 0, "k": 0}),
        }
    }
}

/// Whether the layer is drawn as a Lottie rectangle shape: a box with unsmoothed round corners of
/// one radius, or an animated radius (which sets all four).
fn rect_shape(n: &Node) -> bool {
    let boxed = matches!(n.kind, NodeKind::Rectangle | NodeKind::Section { .. }) || n.kind.is_frame_like();
    let c = &n.corners;
    boxed && c.style.is_round() && c.smoothing == 0.0 && (c.uniform().is_some() || n.motion.animates(AnimProperty::CornerRadius))
}

/// Lottie's fill rule (`r`) for a winding rule: 1 non-zero, 2 even-odd.
fn fill_rule(w: WindingRule) -> u8 {
    match w {
        WindingRule::NonZero => 1,
        WindingRule::EvenOdd => 2,
    }
}

/// A shape group: `items` drawn with `paints`, under an identity transform.
fn group(items: Vec<Value>, paints: Vec<Value>) -> Value {
    let still = |k: Value| json!({"a": 0, "k": k});
    let tr = json!({"ty": "tr", "p": still(json!([0, 0])), "a": still(json!([0, 0])), "s": still(json!([100, 100])), "r": still(json!(0)), "o": still(json!(100)), "sk": still(json!(0)), "sa": still(json!(0))});
    let it = [items, paints, vec![tr]].concat();
    json!({"ty": "gr", "it": it})
}

/// One keyframe at frame `t`, easing into the next one by `ease`.
fn key(t: f64, s: Vec<f64>, ease: Ease) -> Value {
    let mut k = json!({"t": t, "s": s});
    match ease.control_points() {
        Some([x1, y1, x2, y2]) => {
            k["o"] = json!({"x": [wide(x1)], "y": [wide(y1)]});
            k["i"] = json!({"x": [wide(x2)], "y": [wide(y2)]});
        }
        None if ease == Ease::Hold => k["h"] = json!(1),
        // A spring's own key leads linearly into its first sample.
        None => {
            k["o"] = json!({"x": [0.0], "y": [0.0]});
            k["i"] = json!({"x": [1.0], "y": [1.0]});
        }
    }
    k
}

fn numbers(v: AnimValue) -> Vec<f64> {
    match v {
        AnimValue::Scalar(s) => vec![s],
        AnimValue::Vec2(p) => vec![p.x, p.y],
        AnimValue::Color(c) => vec![wide(c.r), wide(c.g), wide(c.b), wide(c.a)],
    }
}

/// `x` as the f64 it was written as (0.42, not 0.41999998…).
fn wide(x: f32) -> f64 {
    x.to_string().parse().unwrap_or(x as f64)
}

/// A path as Lottie path shapes (`sh`), one per subpath: vertices with their in and out tangents
/// relative to them.
fn paths(path: &BezPath) -> Vec<Value> {
    #[derive(Default)]
    struct Sub {
        v: Vec<Point>,
        i: Vec<Vec2>,
        o: Vec<Vec2>,
    }
    fn flush(out: &mut Vec<Value>, mut s: Sub, closed: bool) {
        if s.v.is_empty() {
            return;
        }
        // A closed subpath that comes back to its start: the last vertex is the first one.
        if closed && s.v.len() > 1 && s.v.first().zip(s.v.last()).is_some_and(|(a, b)| (*a - *b).hypot() < 1e-9) {
            s.v.pop();
            s.o.pop();
            if let Some(i) = s.i.pop() {
                s.i[0] = i;
            }
        }
        let pts = |v: &[Point]| v.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
        let vecs = |v: &[Vec2]| v.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
        out.push(json!({"ty": "sh", "ks": {"a": 0, "k": {"c": closed, "v": pts(&s.v), "i": vecs(&s.i), "o": vecs(&s.o)}}}));
    }
    fn curve(sub: &mut Sub, c1: Point, c2: Point, p: Point) {
        if let (Some(last), Some(o)) = (sub.v.last().copied(), sub.o.last_mut()) {
            *o = c1 - last;
        }
        sub.v.push(p);
        sub.i.push(c2 - p);
        sub.o.push(Vec2::ZERO);
    }
    let mut out = Vec::new();
    let mut sub = Sub::default();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                flush(&mut out, std::mem::take(&mut sub), false);
                sub.v.push(p);
                sub.i.push(Vec2::ZERO);
                sub.o.push(Vec2::ZERO);
            }
            PathEl::LineTo(p) => {
                let last = sub.v.last().copied().unwrap_or(p);
                curve(&mut sub, last, p, p);
            }
            PathEl::QuadTo(c, p) => {
                let last = sub.v.last().copied().unwrap_or(p);
                curve(&mut sub, last + (c - last) * (2.0 / 3.0), p + (c - p) * (2.0 / 3.0), p);
            }
            PathEl::CurveTo(c1, c2, p) => curve(&mut sub, c1, c2, p),
            PathEl::ClosePath => flush(&mut out, std::mem::take(&mut sub), true),
        }
    }
    flush(&mut out, sub, false);
    out
}

#[cfg(test)]
mod tests {
    use super::paths;
    use crate::Session;
    use figcraft_doc::NodeId;
    use figcraft_geom::BezPath;
    use serde_json::{Value, json};

    /// A session with a 1 s, 30 fps timeline and a 200 × 200 frame, and the frame's id.
    fn stage() -> (Session, Value) {
        let mut s = Session::new();
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30})).expect("timeline");
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Stage"})).expect("frame")["id"].clone();
        (s, frame)
    }

    fn id(v: &Value) -> NodeId {
        NodeId(v.as_u64().expect("id"))
    }

    /// The export of `root` with a sampling `budget`.
    fn export(s: &Session, root: &Value, budget: usize) -> (Value, Vec<String>) {
        let doc = s.doc().expect("doc");
        super::write(doc, id(root), doc.timelines.values().next().copied().unwrap_or_default(), budget)
    }

    fn layer<'a>(lottie: &'a Value, name: &str) -> &'a Value {
        lottie["layers"].as_array().and_then(|l| l.iter().find(|l| l["nm"] == name)).expect("layer")
    }

    /// Every item of type `ty` in shape list `items`, groups searched too.
    fn items<'a>(list: &'a Value, ty: &str, out: &mut Vec<&'a Value>) {
        for it in list.as_array().into_iter().flatten() {
            if it["ty"] == ty {
                out.push(it);
            }
            items(&it["it"], ty, out);
        }
    }

    /// A vector of two squares, one inside the other, on `frame`.
    fn nested_squares(s: &mut Session, frame: &Value) -> NodeId {
        let path = "M0 0 L40 0 L40 40 L0 40 Z M10 10 L30 10 L30 30 L10 30 Z";
        let v =
            s.execute("node.create", &json!({"type": "vector", "path": path, "parent": frame, "name": "Squares", "props": {"fills": ["#ff0000"]}}));
        id(&v.expect("vector")["id"])
    }

    #[test]
    fn an_even_odd_vector_keeps_its_hole() {
        let (mut s, frame) = stage();
        let v = nested_squares(&mut s, &frame);
        if let figcraft_doc::NodeKind::Vector { network } = &mut s.doc_mut().expect("doc").node_mut(v).expect("vector").kind {
            for r in &mut network.regions {
                r.winding = figcraft_doc::WindingRule::EvenOdd;
            }
        }
        let (lottie, _) = export(&s, &frame, 1000);
        let mut fills = Vec::new();
        items(&layer(&lottie, "Squares")["shapes"], "fl", &mut fills);
        assert!(!fills.is_empty() && fills.iter().all(|f| f["r"] == 2), "filled even-odd: {fills:?}");
    }

    #[test]
    fn vector_regions_keep_their_own_paints() {
        use figcraft_color::{Color, Gradient, GradientKind, Paint, PaintKind};
        let (mut s, frame) = stage();
        let v = nested_squares(&mut s, &frame);
        let gradient = Paint { kind: PaintKind::Gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK)), ..Paint::solid(Color::BLACK) };
        if let figcraft_doc::NodeKind::Vector { network } = &mut s.doc_mut().expect("doc").node_mut(v).expect("vector").kind {
            // Each square a region of its own: the outer one blue, the inner one green over a gradient.
            let loops: Vec<_> = network.regions.iter().flat_map(|r| r.loops.clone()).collect();
            assert_eq!(loops.len(), 2, "two squares");
            let paints = [vec![Paint::solid(Color::new(0.0, 0.0, 1.0, 1.0))], vec![gradient, Paint::solid(Color::new(0.0, 1.0, 0.0, 1.0))]];
            network.regions = loops
                .into_iter()
                .zip(paints)
                .map(|(lp, fills)| figcraft_doc::Region { loops: vec![lp], fills: Some(fills), ..Default::default() })
                .collect();
        }
        let (lottie, warnings) = export(&s, &frame, 1000);
        let groups = layer(&lottie, "Squares")["shapes"].as_array().expect("shapes").clone();
        let colour = |g: &Value| {
            let mut fills = Vec::new();
            items(&g["it"], "fl", &mut fills);
            fills.iter().map(|f| f["c"]["k"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(groups.len(), 2, "a group per region: {groups:?}");
        // Top first: the inner square, drawn last, then the outer one.
        assert_eq!((colour(&groups[0]), colour(&groups[1])), (vec![json!([0.0, 1.0, 0.0])], vec![json!([0.0, 0.0, 1.0])]));
        assert!(warnings.iter().any(|w| w.contains("Squares") && w.contains("gradient")), "{warnings:?}");
    }

    #[test]
    fn regions_with_their_own_paint_frame_fill_each_on_their_own() {
        let (mut s, frame) = stage();
        let v = nested_squares(&mut s, &frame);
        if let figcraft_doc::NodeKind::Vector { network } = &mut s.doc_mut().expect("doc").node_mut(v).expect("vector").kind {
            // The squares as two even-odd regions taking the layer's fill, each in its own paint
            // frame: the canvas fills both, the inner one is no hole.
            let space = figcraft_doc::RegionPaintSpace { width: 40.0, height: 40.0, transform: figcraft_geom::Affine::IDENTITY };
            let loops: Vec<_> = network.regions.iter().flat_map(|r| r.loops.clone()).collect();
            network.regions = loops
                .into_iter()
                .map(|lp| figcraft_doc::Region {
                    loops: vec![lp],
                    winding: figcraft_doc::WindingRule::EvenOdd,
                    paint_space: Some(space),
                    ..Default::default()
                })
                .collect();
        }
        let (lottie, _) = export(&s, &frame, 1000);
        let groups = layer(&lottie, "Squares")["shapes"].as_array().expect("shapes").clone();
        assert_eq!(groups.len(), 2, "a group per region: {groups:?}");
        for g in &groups {
            let mut fills = Vec::new();
            items(&g["it"], "fl", &mut fills);
            assert_eq!(fills.len(), 1, "each region filled with the layer's fill: {g}");
        }
    }

    #[test]
    fn a_scaled_layer_keeps_its_scale_under_motion() {
        use figcraft_doc::anim::motion;
        let (mut s, frame) = stage();
        let r =
            s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Big"})).expect("rect")["id"]
                .clone();
        // An imported layer whose transform carries a scale of 2 across and 3 down.
        let node = s.doc_mut().expect("doc").node_mut(id(&r)).expect("rect");
        node.transform = figcraft_geom::Affine::new([2.0, 0.0, 0.0, 3.0, 10.0, 10.0]);
        for (time, k) in [(0, 1.0), (1000, 1.5)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Scale", "time": time, "value": {"Vec2": {"x": k, "y": k}}})).expect("key");
        }
        let (lottie, _) = export(&s, &frame, 1000);
        let keys = layer(&lottie, "Big")["ks"]["s"]["k"].as_array().expect("keys").clone();
        let doc = s.doc().expect("doc");
        let page = doc.first_page().expect("page");
        for (k, t) in [(&keys[0], 0.0), (&keys[1], 1000.0)] {
            let c = motion::evaluate(doc, page, t).node(id(&r)).expect("rect").transform.as_coeffs();
            let (across, down) = (c[0].hypot(c[1]) * 100.0, c[2].hypot(c[3]) * 100.0);
            let (sx, sy) = (k["s"][0].as_f64().expect("x"), k["s"][1].as_f64().expect("y"));
            assert!((sx - across).abs() < 1e-6 && (sy - down).abs() < 1e-6, "at {t} ms: {sx} × {sy}, played {across} × {down}");
        }
    }

    #[test]
    fn a_spring_past_the_budget_ends_on_its_last_sample() {
        let (mut s, frame) = stage();
        let r = s
            .execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Springy"}))
            .expect("rect")["id"]
            .clone();
        for (time, k) in [(0, 1.0), (500, 2.0), (1000, 3.0)] {
            s.execute("motion.keyframe", &json!({"ids": [r], "property": "Scale", "time": time, "value": {"Vec2": {"x": k, "y": k}}})).expect("key");
        }
        s.execute("motion.keyframeEase", &json!({"node": r, "property": "Scale", "time": 0, "ease": "SpringBouncy"})).expect("spring");
        let (lottie, warnings) = export(&s, &frame, 5);
        let keys = layer(&lottie, "Springy")["ks"]["s"]["k"].as_array().expect("keys").clone();
        let times: Vec<f64> = keys.iter().map(|k| k["t"].as_f64().expect("t")).collect();
        assert_eq!(times, [0.0, 1.0, 2.0, 3.0, 4.0, 5.0], "the key and five samples, no later keys to slide towards");
        assert!(warnings.iter().any(|w| w.contains("sampled keyframes")), "{warnings:?}");
    }

    #[test]
    fn layers_past_the_sampling_budget_hold_their_first_frame() {
        let mut s = Session::new();
        s.execute("motion.timeline", &json!({"duration": 1000, "fps": 30})).expect("timeline");
        let frame = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Stage"})).expect("frame")["id"].clone();
        let names = ["A", "B", "C", "D"];
        let mut rects = Vec::new();
        for name in names {
            let rect = json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": name});
            rects.push(s.execute("shape.rectangle", &rect).expect("rect")["id"].clone());
        }
        let group = s.execute("object.group", &json!({"ids": rects, "name": "Fade"})).expect("group")["id"].clone();
        // Half visible at the start, gone at the end: every layer inside is sampled.
        for (time, v) in [(0, 0.5), (1000, 0.0)] {
            s.execute("motion.keyframe", &json!({"ids": [group], "property": "Opacity", "time": time, "value": {"Scalar": v}})).expect("key");
        }
        let doc = s.doc().expect("doc");
        let root = figcraft_doc::NodeId(frame.as_u64().expect("id"));
        // Enough for one layer's 30 frames and part of a second.
        let (lottie, warnings) = super::write(doc, root, doc.timelines.values().next().copied().unwrap_or_default(), 40);
        assert!(warnings.iter().any(|w| w.contains("sampled keyframes")), "{warnings:?}");
        let layers = lottie["layers"].as_array().expect("layers");
        let mut held = 0;
        for name in names {
            let o = &layers.iter().find(|l| l["nm"] == name).expect("layer")["ks"]["o"];
            let first = if o["a"] == 1 {
                o["k"][0]["s"][0].as_f64()
            } else {
                held += 1;
                o["k"].as_f64()
            };
            assert_eq!(first, Some(50.0), "{name} starts half visible: {o}");
        }
        assert!(held > 0, "past the budget, layers hold their first frame");
    }

    #[test]
    fn a_closed_path_ends_on_its_first_vertex_once() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.curve_to((5.0, 0.0), (10.0, 5.0), (10.0, 10.0));
        p.line_to((0.0, 10.0));
        p.line_to((0.0, 0.0));
        p.close_path();
        p.move_to((20.0, 20.0));
        p.line_to((30.0, 20.0));
        let out = paths(&p);
        assert_eq!(out.len(), 2, "one shape per subpath");
        let k = &out[0]["ks"]["k"];
        assert_eq!((k["c"].as_bool(), k["v"].as_array().map(Vec::len)), (Some(true), Some(3)), "{k}");
        assert_eq!(k["o"][0], serde_json::json!([5.0, 0.0]), "the curve leaves the first vertex along its first handle");
        assert_eq!(k["i"][1], serde_json::json!([0.0, -5.0]), "and reaches the second along its second");
        assert_eq!(out[1]["ks"]["k"]["c"], false, "an open subpath stays open");
    }
}
