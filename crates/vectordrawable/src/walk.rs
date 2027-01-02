//! The layer walk: what each layer paints, bottom to top, as paths and groups in viewport space.
//!
//! The order follows the renderer: a layer's fills, its children (clipped by a clipping frame,
//! masked runs clipped by their mask), then its strokes. A layer's opacity is folded into the
//! colours of what it paints; that is exact unless two of those shapes overlap (a Vector Drawable
//! group has no opacity of its own), which [`Compat`] decides.

use figcraft_color::{BlendMode, Paint, PaintKind};
use figcraft_doc::{Document, EffectKind, MaskType, Node, NodeId, NodeKind};
use figcraft_geom::{Affine, BezPath, Rect, Shape};
use figcraft_render::{FillRule, MAX_EXPORT_DEPTH};

use crate::model::{Fill, GroupItem, GroupXf, Item, ItemKind, NativeStroke, PathItem};
use crate::paint::{GradOut, gradient, nonzero};
use crate::warnings::{Warn, Warnings};
use crate::{Compat, VdOptions, stroke, text};

/// The largest coordinate written: past it a 32-bit float (what Android parses path data into)
/// can't place points to a fraction of a dp.
const MAX_COORD: f64 = 1e7;

pub(crate) struct Walker<'a> {
    doc: &'a Document,
    opts: &'a VdOptions,
    warn: Warnings,
    names: std::collections::BTreeSet<String>,
    /// The next suffix to try for each base name (names only get taken, so none before it is free).
    next_suffix: std::collections::BTreeMap<String, usize>,
    /// Path elements written so far, over every layer and paint: each paint writes its own copy of
    /// the layer's geometry, so a few complex layers with many paints add up.
    elements: usize,
    /// Most path elements the export may write ([`MAX_ELEMENTS`]; a field so tests can lower it).
    limit: usize,
}

/// Most path elements one export writes in all.
const MAX_ELEMENTS: usize = 8_000_000;

/// Every coordinate of `p` finite and within [`MAX_COORD`].
fn writable(p: &BezPath) -> bool {
    use figcraft_geom::kurbo::PathEl::*;
    let ok = |q: figcraft_geom::Point| q.x.is_finite() && q.y.is_finite() && q.x.abs() <= MAX_COORD && q.y.abs() <= MAX_COORD;
    p.elements().iter().all(|el| match *el {
        MoveTo(a) | LineTo(a) => ok(a),
        QuadTo(a, b) => ok(a) && ok(b),
        CurveTo(a, b, c) => ok(a) && ok(b) && ok(c),
        ClosePath => true,
    })
}

fn baked(p: &BezPath, xf: Affine) -> BezPath {
    let mut out = p.clone();
    out.apply_affine(xf);
    out
}

fn union(items: &[Item]) -> Option<Rect> {
    items.iter().map(|i| i.bbox).reduce(|a, b| a.union(b))
}

fn normal(b: BlendMode) -> bool {
    matches!(b, BlendMode::Normal | BlendMode::PassThrough)
}

impl<'a> Walker<'a> {
    pub fn new(doc: &'a Document, opts: &'a VdOptions) -> Self {
        Self { doc, opts, warn: Warnings::default(), names: Default::default(), next_suffix: Default::default(), elements: 0, limit: MAX_ELEMENTS }
    }

    /// Reports that the export drew nothing at all (named after `layer`).
    pub fn nothing_drawn(&mut self, layer: &str) {
        if self.opts.compat != Compat::Ignore {
            self.warn.add(Warn::NothingDrawn, layer);
        }
    }

    pub fn finish(self) -> Vec<String> {
        self.warn.finish()
    }

    fn note(&mut self, w: Warn, n: &Node) {
        if self.opts.compat != Compat::Ignore {
            self.warn.add(w, &n.name);
        }
    }

    /// Charge the final geometry only. A path that does not fit leaves room for later layers.
    fn reserve_path(&mut self, path: &BezPath, n: &Node) -> bool {
        let count = path.elements().len();
        if count > self.limit.saturating_sub(self.elements) {
            self.note(Warn::ElementLimit, n);
            return false;
        }
        self.elements += count;
        true
    }

    /// `name` as an `android:name` not used yet in this file (repeats get `_2`, `_3`…).
    fn unique(&mut self, name: &str) -> String {
        let base: String = name.chars().take(200).collect();
        let base = if base.trim().is_empty() { "layer".to_string() } else { base };
        let mut k = self.next_suffix.get(&base).copied().unwrap_or(1);
        let mut stem = base.clone();
        // Bounded: a set of n names leaves one of the first n + 1 candidates free. A counter
        // that has run out (`usize::MAX`) continues from a longer stem instead of repeating.
        let name = loop {
            let candidate = if k == 1 { stem.clone() } else { format!("{stem}_{k}") };
            if !self.names.contains(&candidate) {
                k = k.saturating_add(1);
                break candidate;
            }
            if k == usize::MAX {
                stem = candidate;
                k = 2;
            } else {
                k += 1;
            }
        };
        let longer = stem.len() > base.len();
        self.next_suffix.insert(base, if longer { usize::MAX } else { k });
        self.names.insert(name.clone());
        name
    }

    /// What layer `id` paints, drawn through `xf` (its parent's space → viewport).
    pub fn node(&mut self, id: NodeId, xf: Affine, depth: usize) -> Vec<Item> {
        let doc = self.doc;
        let Some(n) = doc.node(id) else { return Vec::new() };
        if depth > MAX_EXPORT_DEPTH || !n.visible || (n.is_mask && !n.show_mask) {
            return Vec::new();
        }
        let op = n.opacity;
        if !(op.is_finite() && op > 0.0) {
            return Vec::new();
        }
        let xf = xf * n.transform;
        self.effects(n);
        if !normal(n.blend) {
            self.note(Warn::Blend, n);
        }
        let before_layer = self.elements;
        let mut items = Vec::new();
        if matches!(n.kind, NodeKind::Text(_)) {
            self.text(n, xf, &mut items);
        } else {
            self.shape(n, xf, depth, &mut items);
        }
        if op < 1.0 {
            if Item::overlap(&items) {
                match self.opts.compat {
                    Compat::BestEffort => {
                        self.note(Warn::OpacityApprox, n);
                        Item::scale_alpha(&mut items, op);
                    }
                    Compat::Exact => {
                        self.elements = before_layer;
                        self.note(Warn::OpacityOmitted, n);
                        return Vec::new();
                    }
                    Compat::Ignore => {}
                }
            } else {
                Item::scale_alpha(&mut items, op);
            }
        }
        if self.opts.include_names && !items.is_empty() {
            let container = !matches!(n.kind, NodeKind::BooleanOp { .. }) && !n.children.is_empty();
            if container {
                let bbox = union(&items).unwrap_or(Rect::ZERO);
                let name = Some(self.unique(&n.name));
                items = vec![Item { kind: ItemKind::Group(GroupItem { name, xf: None, clip: None, children: items }), bbox }];
            } else {
                for it in &mut items {
                    let name = Some(self.unique(&n.name));
                    match &mut it.kind {
                        ItemKind::Path(p) => p.name = name,
                        ItemKind::Group(g) => g.name = name,
                    }
                }
            }
        }
        items
    }

    /// Effects have no Vector Drawable equivalent: each kind is noted.
    fn effects(&mut self, n: &Node) {
        for e in n.effects.iter().filter(|e| e.visible) {
            let w = match e.kind {
                EffectKind::DropShadow(_) => Warn::DropShadow,
                EffectKind::InnerShadow(_) => Warn::InnerShadow,
                EffectKind::LayerBlur(_) => Warn::LayerBlur,
                EffectKind::BackgroundBlur(_) => Warn::BackgroundBlur,
                EffectKind::Noise(_) => Warn::Noise,
                EffectKind::Texture(_) => Warn::Texture,
                EffectKind::Glass(_) => Warn::Glass,
                EffectKind::Shader(_) => Warn::Shader,
            };
            self.note(w, n);
        }
    }

    fn text(&mut self, n: &Node, xf: Affine, items: &mut Vec<Item>) {
        let Some(runs) = text::runs(n) else { return };
        for (path, fills) in &runs {
            for p in fills {
                self.fill(n, p, path, false, xf, items);
            }
        }
        if n.has_visible_stroke() {
            // Glyph outlines are closed: inside and outside strokes follow them, as on the canvas.
            let even = stroke::outline_even_odd(n, true);
            for (path, _) in &runs {
                let area = figcraft_render::draw::stroke_area(n, path, true);
                for p in &n.strokes {
                    self.fill(n, p, &area, even, xf, items);
                }
            }
        }
    }

    fn shape(&mut self, n: &Node, xf: Affine, depth: usize, items: &mut Vec<Item>) {
        let doc = self.doc;
        let outline = match n.kind {
            NodeKind::Group | NodeKind::Page { .. } => None,
            _ => figcraft_render::node_outline(doc, n),
        };
        let boolean = matches!(n.kind, NodeKind::BooleanOp { .. });
        let closed = figcraft_doc::geometry::is_closed(n) || boolean;
        if closed && let Some((path, rule)) = &outline {
            for p in &n.fills {
                self.fill(n, p, path, *rule == FillRule::EvenOdd, xf, items);
            }
        }
        let strokes_under = n.strokes_under_children();
        if strokes_under && n.has_visible_stroke() {
            self.strokes(n, outline.as_ref().map(|(p, _)| p), closed, xf, items);
        }
        if !boolean && !n.children.is_empty() && !n.hides_contents() {
            let before_children = self.elements;
            let kids = self.children(n, xf, depth);
            let clips = n.clip && n.kind.is_frame_like();
            match &outline {
                Some((path, rule)) if clips => {
                    if let Some(g) = self.clipped(n, &baked(path, xf), *rule == FillRule::EvenOdd, kids) {
                        items.push(g);
                    } else {
                        self.elements = before_children;
                    }
                }
                _ => items.extend(kids),
            }
        }
        if !strokes_under && n.has_visible_stroke() {
            self.strokes(n, outline.as_ref().map(|(p, _)| p), closed, xf, items);
        }
    }

    /// `n`'s children, bottom to top; a visible mask clips the layers above it (up to the next
    /// mask) to its outline.
    fn children(&mut self, n: &Node, xf: Affine, depth: usize) -> Vec<Item> {
        let doc = self.doc;
        let mut out = Vec::new();
        for run in doc.paint_runs(n) {
            let Some(&first) = n.children.get(run.start) else { continue };
            let Some(m) = doc.node(first).filter(|m| m.is_mask && m.visible) else {
                out.extend(self.node(first, xf, depth + 1));
                continue;
            };
            // A shown mask also draws as a layer, under what it masks.
            if m.show_mask {
                out.extend(self.node(first, xf, depth + 1));
            }
            if m.mask_type != MaskType::Vector {
                match self.opts.compat {
                    Compat::BestEffort => self.note(Warn::MaskApprox, m),
                    Compat::Exact => {
                        self.note(Warn::MaskOmitted, m);
                        continue;
                    }
                    Compat::Ignore => {}
                }
            }
            // A mask without an outline shows nothing of what it masks.
            let Some((outline, rule)) = figcraft_render::subtree_outline(doc, m, depth + 1) else { continue };
            let before_run = self.elements;
            let mut kids = Vec::new();
            for k in n.children.get(run.start + 1..run.end).unwrap_or(&[]) {
                kids.extend(self.node(*k, xf, depth + 1));
            }
            if let Some(g) = self.clipped(m, &baked(&outline, xf * m.transform), rule == FillRule::EvenOdd, kids) {
                out.push(g);
            } else {
                self.elements = before_run;
            }
        }
        out
    }

    /// `kids` in a group clipped to `clip` (viewport space). A `<clip-path>` has no fill rule:
    /// an even-odd outline is rewritten as non-zero first.
    fn clipped(&mut self, n: &Node, clip: &BezPath, even: bool, kids: Vec<Item>) -> Option<Item> {
        if kids.is_empty() {
            return None;
        }
        if !writable(clip) {
            self.note(Warn::TooLarge, n);
            return None;
        }
        let clip = if even && self.opts.compat != Compat::Ignore {
            match nonzero(clip) {
                Some(p) => {
                    // Exact either way, but bestEffort reports the rewrite as it does for fills.
                    if self.opts.compat == Compat::BestEffort {
                        self.note(Warn::ClipEvenOddRewritten, n);
                    }
                    p
                }
                None if self.opts.compat == Compat::Exact => {
                    self.note(Warn::ClipEvenOddOmitted, n);
                    return None;
                }
                None => {
                    self.note(Warn::ClipEvenOddApprox, n);
                    clip.clone()
                }
            }
        } else {
            clip.clone()
        };
        if clip.elements().is_empty() || !self.reserve_path(&clip, n) {
            return None;
        }
        let bbox = union(&kids)?.intersect(clip.bounding_box());
        Some(Item { kind: ItemKind::Group(GroupItem { name: None, xf: None, clip: Some(clip), children: kids }), bbox })
    }

    fn strokes(&mut self, n: &Node, outline: Option<&BezPath>, closed: bool, xf: Affine, items: &mut Vec<Item>) {
        if let Some(parts) = figcraft_render::draw::segment_strokes(n) {
            for (area, paints) in parts {
                for paint in paints.iter() {
                    self.fill(n, paint, &area, false, xf, items);
                }
            }
            return;
        }
        let native = stroke::native(n, xf);
        let mut area: Option<(BezPath, bool)> = None;
        for p in &n.strokes {
            if !p.visible || p.opacity <= 0.0 {
                continue;
            }
            if let (Some(nat), PaintKind::Solid { color }) = (&native, &p.kind) {
                if !normal(p.blend) {
                    self.note(Warn::Blend, n);
                }
                let color = color.with_alpha(color.a * p.opacity.clamp(0.0, 1.0));
                let data = baked(&nat.path, xf);
                if color.a <= 0.0 || data.elements().is_empty() {
                    continue;
                }
                if !writable(&data) {
                    self.note(Warn::TooLarge, n);
                    continue;
                }
                if !self.reserve_path(&data, n) {
                    continue;
                }
                // Room for caps and mitred corners around the line.
                let reach = nat.width / 2.0 * nat.miter.max(std::f64::consts::SQRT_2);
                let bbox = data.bounding_box().inflate(reach, reach);
                let stroke = NativeStroke { color, width: nat.width, cap: nat.cap, join: nat.join, miter: nat.miter };
                let path = PathItem { name: None, data, fill: None, stroke: Some(stroke), even_odd: false };
                items.push(Item { kind: ItemKind::Path(path), bbox });
                continue;
            }
            if area.is_none() {
                let geom = match &n.kind {
                    NodeKind::BooleanOp { .. } => outline.cloned(),
                    _ => figcraft_doc::geometry::stroke_geometry(n),
                };
                let Some(g) = geom else { return };
                area = Some(((*figcraft_render::draw::stroke_area(n, &g, closed)).clone(), stroke::outline_even_odd(n, closed)));
            }
            if let Some((a, even)) = &area {
                self.fill(n, p, a, *even, xf, items);
            }
        }
    }

    /// Paint `p` filling `path` (layer space, even-odd when `even`) of layer `n`.
    fn fill(&mut self, n: &Node, p: &Paint, path: &BezPath, even: bool, xf: Affine, items: &mut Vec<Item>) {
        if !p.visible || p.opacity <= 0.0 || path.elements().is_empty() {
            return;
        }
        let opacity = p.opacity.clamp(0.0, 1.0);
        let fill = match &p.kind {
            PaintKind::Solid { color } => {
                let c = color.with_alpha(color.a * opacity);
                if c.a <= 0.0 {
                    return;
                }
                Some(Fill::Solid(c))
            }
            PaintKind::Gradient(_) => None,
            PaintKind::Image(_) => {
                self.note(Warn::ImageFill, n);
                return;
            }
            PaintKind::Pattern(_) => {
                self.note(Warn::PatternFill, n);
                return;
            }
        };
        let mut grad = None;
        if let PaintKind::Gradient(g) = &p.kind {
            let diamond = g.kind == figcraft_color::GradientKind::Diamond;
            if diamond {
                match self.opts.compat {
                    Compat::BestEffort => self.note(Warn::DiamondApprox, n),
                    Compat::Exact => {
                        self.note(Warn::DiamondOmitted, n);
                        return;
                    }
                    Compat::Ignore => return,
                }
            }
            grad = Some(gradient(g, opacity, xf, n.width, n.height, diamond));
        }
        if !normal(p.blend) {
            self.note(Warn::Blend, n);
        }
        let data = baked(path, xf);
        if !writable(&data) {
            self.note(Warn::TooLarge, n);
            return;
        }
        let (data, even_odd) = if even && self.opts.compat == Compat::BestEffort {
            match nonzero(&data) {
                Some(nz) => {
                    self.note(Warn::EvenOddRewritten, n);
                    (nz, false)
                }
                None => {
                    self.note(Warn::EvenOddKept, n);
                    (data, true)
                }
            }
        } else {
            (data, even)
        };
        if data.elements().is_empty() || matches!((&fill, &grad), (None, None | Some(GradOut::Nothing))) || !self.reserve_path(&data, n) {
            return;
        }
        let bbox = data.bounding_box();
        let path_item = |data: BezPath, fill: Fill| PathItem { name: None, data, fill: Some(fill), stroke: None, even_odd };
        match (fill, grad) {
            (Some(f), _) => items.push(Item { kind: ItemKind::Path(path_item(data, f)), bbox }),
            (None, Some(GradOut::Solid(c))) => items.push(Item { kind: ItemKind::Path(path_item(data, Fill::Solid(c))), bbox }),
            (None, Some(GradOut::Plain(g))) => items.push(Item { kind: ItemKind::Path(path_item(data, Fill::Gradient(g))), bbox }),
            (None, Some(GradOut::Grouped { xf: gxf, inverse, grad: g })) => {
                let inner = Item { kind: ItemKind::Path(path_item(baked(&data, inverse), Fill::Gradient(g))), bbox };
                let group: GroupXf = gxf;
                items.push(Item { kind: ItemKind::Group(GroupItem { name: None, xf: Some(group), clip: None, children: vec![inner] }), bbox });
            }
            (None, Some(GradOut::Nothing) | None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rejected_frame_clip_refunds_its_native_stroke() {
        let (mut doc, page) = crate::tests::doc();
        let frame = doc.create(page, NodeKind::Frame, "Clip", 0.0, 0.0, 50.0, 50.0).unwrap();
        let f = doc.get_mut(frame).unwrap();
        f.fills.clear();
        f.clip = true;
        let r = doc.create(frame, NodeKind::Rectangle, "Stroke", 5.0, 5.0, 20.0, 20.0).unwrap();
        let n = doc.get_mut(r).unwrap();
        n.fills.clear();
        n.strokes = vec![Paint::solid(crate::tests::hex("112233"))];
        n.stroke.weight = 2.0;
        n.stroke.align = figcraft_doc::StrokeAlign::Center;
        let opts = VdOptions::default();
        let mut w = Walker::new(&doc, &opts);
        assert!(!w.node(r, Affine::IDENTITY, 0).is_empty());
        let stroke = w.elements;
        assert!(stroke > 0);
        w.elements = MAX_ELEMENTS - stroke;
        assert!(w.node(frame, Affine::IDENTITY, 0).is_empty());
        assert!(!w.node(r, Affine::IDENTITY, 0).is_empty());
        assert!(w.node(r, Affine::IDENTITY, 0).is_empty());
        assert!(w.finish().iter().any(|s| s.contains("path elements")));
    }

    #[test]
    fn discarded_opacity_group_leaves_room_for_later_shapes() {
        let (mut doc, page) = crate::tests::doc();
        let group = doc.create(page, NodeKind::Group, "Group", 0.0, 0.0, 40.0, 40.0).unwrap();
        doc.get_mut(group).unwrap().opacity = 0.5;
        let a = crate::tests::rect(&mut doc, group, "A", 0.0, 0.0, 20.0, 20.0, "FF0000");
        crate::tests::rect(&mut doc, group, "B", 5.0, 5.0, 20.0, 20.0, "00FF00");
        let opts = VdOptions { compat: Compat::Exact, ..Default::default() };
        let mut w = Walker::new(&doc, &opts);
        assert!(!w.node(a, Affine::IDENTITY, 0).is_empty());
        w.elements = MAX_ELEMENTS - 2 * w.elements;
        assert!(w.node(group, Affine::IDENTITY, 0).is_empty());
        assert!(!w.node(a, Affine::IDENTITY, 0).is_empty());
    }

    #[test]
    fn written_fills_strokes_and_clips_share_the_element_limit() {
        let (mut doc, page) = crate::tests::doc();
        let id = crate::tests::rect(&mut doc, page, "Tile", 0.0, 0.0, 12.0, 12.0, "336699");
        let n = doc.get_mut(id).unwrap();
        n.strokes = vec![Paint::solid(crate::tests::hex("112233"))];
        n.stroke.weight = 2.0;
        n.stroke.align = figcraft_doc::StrokeAlign::Center;
        let n = doc.get(id).unwrap();
        let opts = VdOptions::default();
        let mut w = Walker::new(&doc, &opts);
        let cross = BezPath::from_svg("M0 0L10 10L0 10L10 0Z").unwrap();
        let clip = Rect::new(0.0, 0.0, 12.0, 12.0).to_path(0.1);
        let rewritten = nonzero(&cross).unwrap().elements().len();
        assert!(rewritten > clip.elements().len());
        let xf = Affine::IDENTITY;
        let stroke = stroke::native(n, xf).unwrap().path.elements().len();
        let allowance = stroke + rewritten + 2 * clip.elements().len();
        w.elements = MAX_ELEMENTS - allowance;
        let mut items = Vec::new();
        w.strokes(n, Some(&clip), true, xf, &mut items);
        w.fill(n, &n.fills[0], &cross, true, xf, &mut items);
        let group = w.clipped(n, &clip, false, items).unwrap();
        let mut items = vec![group];
        w.fill(n, &n.fills[0], &cross, true, xf, &mut items);
        assert_eq!(items.len(), 1);
        w.fill(n, &n.fills[0], &clip, false, xf, &mut items);
        assert_eq!(w.elements, MAX_ELEMENTS);
        let xml = crate::xml::document(12.0, 12.0, items);
        let els = crate::tests::elements(&xml);
        let paths = crate::tests::tagged(&els, "path");
        assert_eq!(paths.len(), 3);
        assert!(paths[0].get("strokeWidth").is_some());
        assert!(paths[1].get("fillType").is_none());
        assert_eq!(crate::tests::tagged(&els, "clip-path").len(), 1);
        let commands = els.iter().filter_map(|el| el.get("pathData")).map(|d| BezPath::from_svg(d).unwrap().elements().len()).sum::<usize>();
        assert_eq!(commands, allowance);
        assert!(w.finish().iter().any(|s| s.contains("path elements")));
    }

    fn limit_warned(w: Walker) -> bool {
        w.finish().iter().any(|s| s.contains("path elements"))
    }

    fn stroked_tile() -> (Document, NodeId) {
        let (mut doc, page) = crate::tests::doc();
        let id = crate::tests::rect(&mut doc, page, "Tile", 0.0, 0.0, 12.0, 12.0, "336699");
        let n = doc.get_mut(id).unwrap();
        n.strokes = vec![Paint::solid(crate::tests::hex("112233"))];
        n.stroke.weight = 2.0;
        n.stroke.align = figcraft_doc::StrokeAlign::Center;
        (doc, id)
    }

    #[test]
    fn a_fill_past_the_limit_is_left_out_and_a_smaller_one_still_fits() {
        let (doc, id) = stroked_tile();
        let n = doc.get(id).unwrap();
        let opts = VdOptions::default();
        let mut w = Walker::new(&doc, &opts);
        let big = Rect::new(0.0, 0.0, 12.0, 12.0).to_path(0.1);
        let small = BezPath::from_svg("M0 0L5 0L0 5Z").unwrap();
        assert!(small.elements().len() < big.elements().len());
        w.limit = small.elements().len();
        let mut items = Vec::new();
        w.fill(n, &n.fills[0], &big, false, Affine::IDENTITY, &mut items);
        assert!(items.is_empty());
        assert_eq!(w.elements, 0);
        // Exactly at the limit is kept.
        w.fill(n, &n.fills[0], &small, false, Affine::IDENTITY, &mut items);
        assert_eq!(items.len(), 1);
        assert_eq!(w.elements, w.limit);
        w.fill(n, &n.fills[0], &small, false, Affine::IDENTITY, &mut items);
        assert_eq!(items.len(), 1);
        assert!(limit_warned(w));
    }

    #[test]
    fn a_native_stroke_past_the_limit_is_left_out_and_a_smaller_fill_still_fits() {
        let (doc, id) = stroked_tile();
        let n = doc.get(id).unwrap();
        let opts = VdOptions::default();
        let xf = Affine::IDENTITY;
        let stroke = stroke::native(n, xf).unwrap().path.elements().len();
        let small = BezPath::from_svg("M0 0L5 0L0 5Z").unwrap();
        assert!(small.elements().len() < stroke);
        let outline = Rect::new(0.0, 0.0, 12.0, 12.0).to_path(0.1);
        let mut w = Walker::new(&doc, &opts);
        w.limit = stroke - 1;
        let mut items = Vec::new();
        w.strokes(n, Some(&outline), true, xf, &mut items);
        assert!(items.is_empty());
        assert_eq!(w.elements, 0);
        w.fill(n, &n.fills[0], &small, false, xf, &mut items);
        assert_eq!(items.len(), 1);
        assert!(limit_warned(w));
        // Exactly at the limit is kept, and nothing is warned about.
        let mut w = Walker::new(&doc, &opts);
        w.limit = stroke;
        let mut items = Vec::new();
        w.strokes(n, Some(&outline), true, xf, &mut items);
        assert_eq!(items.len(), 1);
        assert_eq!(w.elements, stroke);
        assert!(!limit_warned(w));
    }

    #[test]
    fn a_clip_past_the_limit_drops_its_group_and_a_smaller_fill_still_fits() {
        let (doc, id) = stroked_tile();
        let n = doc.get(id).unwrap();
        let opts = VdOptions::default();
        let xf = Affine::IDENTITY;
        let clip = Rect::new(0.0, 0.0, 12.0, 12.0).to_path(0.1);
        let small = BezPath::from_svg("M0 0L5 0L0 5Z").unwrap();
        let mut w = Walker::new(&doc, &opts);
        w.limit = small.elements().len();
        let mut kids = Vec::new();
        w.fill(n, &n.fills[0], &small, false, xf, &mut kids);
        assert_eq!(w.elements, w.limit);
        w.limit = w.elements + clip.elements().len() - 1;
        assert!(w.clipped(n, &clip, false, kids.clone()).is_none());
        assert_eq!(w.elements, small.elements().len());
        // Exactly at the limit is kept.
        w.limit += 1;
        assert!(w.clipped(n, &clip, false, kids).is_some());
        assert_eq!(w.elements, w.limit);
        assert!(limit_warned(w));
    }

    #[test]
    fn an_exhausted_suffix_counter_still_finds_a_free_name() {
        let (doc, opts) = (Document::new("File"), VdOptions::default());
        let mut w = Walker::new(&doc, &opts);
        w.next_suffix.insert("a".into(), usize::MAX);
        w.names.insert(format!("a_{}", usize::MAX));
        let first = w.unique("a");
        let second = w.unique("a");
        assert_ne!(first, second);
        assert!(w.names.len() == 3 && w.names.contains(&first) && w.names.contains(&second));
    }
}
