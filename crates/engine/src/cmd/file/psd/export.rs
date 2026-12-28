use std::path::Path;
use std::sync::Arc;

use figcraft_doc::color::{BlendMode, Color, Paint, PaintKind};
use figcraft_doc::geom::{Affine, Rect};
use figcraft_doc::{Document, EffectKind, MaskType, Node, NodeId, NodeKind, TextAlignH, TextAutoResize, TextCase};
use figcraft_format::psd::{self, GroupSpec, GroupStyle, LayerSpec, LayerStyles, MaskRect, MaskSpec, PixelData, PsdBuilder, Shape};
use figcraft_render::{Pixmap, area_pixels, raster_bounds, render_area};

use super::{Error, Job, MAX_DEPTH, MAX_LAYERS, MAX_TOTAL_PIXELS, Progress, Report, SCALES, Stage, Warning, is_psd, report_progress};
use crate::Session;

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSelection {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub output_width: u32,
    pub output_height: u32,
    pub scale: f64,
    pub layers: usize,
}

pub struct ExportSnapshot {
    pub summary: ExportSelection,
    document: Arc<Document>,
    layer: NodeId,
    transform: Affine,
}

fn describe(s: &Session, scale: f64) -> Result<(ExportSelection, NodeId, Affine), Error> {
    if !SCALES.contains(&scale) {
        return Err(Error::Dimensions);
    }
    let ds = s.ds().map_err(|_| Error::NoSelection)?;
    let id = match ds.selection.as_slice() {
        [] => return Err(Error::NoSelection),
        [id] => *id,
        _ => return Err(Error::MultipleSelection),
    };
    let root = ds.doc.node(id).ok_or(Error::NoSelection)?;
    if matches!(root.kind, NodeKind::Page { .. }) || ds.doc.page_of(id) != Some(ds.page) {
        return Err(Error::NotFrame);
    }
    let mut stack = vec![(id, 0)];
    let mut layers = 0;
    while let Some((id, depth)) = stack.pop() {
        if depth > MAX_DEPTH {
            return Err(Error::Nesting);
        }
        let node = ds.doc.node(id).ok_or(Error::Target)?;
        if node.children.len() + stack.len() + layers > MAX_LAYERS + 1 {
            return Err(Error::LayerCount);
        }
        stack.extend(node.children.iter().rev().map(|&child| (child, depth + 1)));
        layers += 1;
    }
    let layers = if root.children.is_empty() {
        usize::from(has_paint(root) || root.kind.text().is_some_and(|t| !t.characters.is_empty()))
    } else {
        layers - usize::from(matches!(root.kind, NodeKind::Frame))
    };
    if layers == 0 {
        return Err(Error::EmptyFrame);
    }
    // Keep frame exports in local coordinates. Standalone layers include their
    // rendered strokes, shadows, rotated geometry and overflowing children.
    let (w, h, transform) = if matches!(root.kind, NodeKind::Frame) {
        (root.width, root.height, Affine::IDENTITY)
    } else {
        let bounds = figcraft_render::export_bounds(&ds.doc, id).ok_or(Error::Dimensions)?;
        let transform = Affine::translate((-bounds.x0, -bounds.y0)) * ds.doc.world_transform(id);
        (bounds.width(), bounds.height(), transform)
    };
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(Error::Dimensions);
    }
    let (rw, rh) = area_pixels(Rect::new(0.0, 0.0, w, h), scale);
    let (output_width, output_height) = (rw as u32, rh as u32);
    psd::dimensions(output_width, output_height)?;
    Ok((ExportSelection { name: root.name.clone(), width: w, height: h, output_width, output_height, scale, layers }, id, transform))
}

pub fn selection(s: &Session, scale: f64) -> Result<ExportSelection, Error> {
    describe(s, scale).map(|(summary, ..)| summary)
}

impl ExportSnapshot {
    pub fn capture(s: &Session, scale: f64) -> Result<Self, Error> {
        let (summary, layer, transform) = describe(s, scale)?;
        let document = s.ds().map_err(|_| Error::Target)?.doc.clone();
        Ok(Self { summary, document, layer, transform })
    }
}

pub fn export_snapshot(snapshot: ExportSnapshot, path: &Path, job: &Job, mut progress: impl FnMut(Progress)) -> Result<Report, Error> {
    if !is_psd(path) {
        return Err(Error::FileType);
    }
    report_progress(job, &mut progress, Stage::RenderLayers, 0, 0)?;
    let ExportSnapshot { summary, document, layer, transform } = snapshot;
    let scale = summary.scale;
    figcraft_text::fontdb::scan_system_fonts_on_demand();
    let mut doc = document.in_srgb().into_owned();
    let root = doc.node_mut(layer).ok_or(Error::Target)?;
    root.transform = transform;
    root.parent = None;
    let canvas = Rect::new(0.0, 0.0, summary.width, summary.height);
    let (width, height) = (summary.output_width, summary.output_height);
    let mut warnings = Vec::new();
    let plans = plan(&doc, layer, true, scale, &mut warnings)?;
    let mut export = Export {
        doc: &doc,
        canvas,
        width,
        height,
        scale,
        used: u64::from(width) * u64::from(height),
        text_index: 0,
        warnings,
        group_styles: Vec::new(),
    };
    let mut builder = PsdBuilder::new(width, height).icc_profile(figcraft_doc::color::ColorProfile::Srgb.icc());
    let mut count = 0;
    let total = plans.iter().map(Plan::count).sum();
    if total > MAX_LAYERS {
        return Err(Error::LayerCount);
    }
    export.emit(&plans, &mut builder, &mut || {
        count += 1;
        report_progress(job, &mut progress, Stage::RenderLayers, count - 1, total)
    })?;
    report_progress(job, &mut progress, Stage::RenderLayers, total, total)?;
    let composite = render_area(&doc, &[layer], canvas, scale).ok_or(Error::Render)?;
    builder.composite(rgba(&composite));
    report_progress(job, &mut progress, Stage::Encode, 0, 0)?;
    let bytes = psd::append_group_styles(builder, export.group_styles)?;
    if bytes.len() as u64 > psd::MAX_FILE_BYTES {
        return Err(Error::FileSize);
    }
    report_progress(job, &mut progress, Stage::Save, 0, 0)?;
    job.guard.write(path, &bytes).map_err(|_| job.check().err().unwrap_or(Error::Write))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(summary.name);
    Ok(Report { name, width, height, layers: total, bytes: bytes.len() as u64, warnings: export.warnings })
}

enum Plan {
    Group { id: NodeId, children: Vec<Plan>, mask: Option<NodeId>, effects: Option<psd::TaggedBlock> },
    Pixels { id: NodeId, background: bool, editable: bool },
}

impl Plan {
    fn count(&self) -> usize {
        match self {
            Self::Group { children, .. } => 1 + children.iter().map(Self::count).sum::<usize>(),
            Self::Pixels { .. } => 1,
        }
    }
}

fn has_paint(node: &Node) -> bool {
    node.fills.iter().chain(&node.strokes).any(painted) || node.effects.iter().any(|e| e.visible)
}

fn painted(p: &Paint) -> bool {
    p.visible && p.opacity > 0.0
}

fn backdrop(child: &Node) -> bool {
    child.visible && child.effects.iter().any(|e| e.visible && matches!(e.kind, EffectKind::BackgroundBlur(_) | EffectKind::Glass(_)))
}

fn group_mask(doc: &Document, node: &Node) -> Option<NodeId> {
    if !matches!(node.kind, NodeKind::Group) {
        return None;
    }
    let id = *node.children.first()?;
    let mask = doc.node(id)?;
    if !mask.is_mask
        || !mask.visible
        || mask.mask_type != MaskType::Alpha
        || mask.show_mask
        || node.children.len() < 2
        || mask.effects.iter().any(|effect| effect.visible)
    {
        return None;
    }
    let has_other_masks = node.children.iter().skip(1).filter_map(|id| doc.node(*id)).any(|child| child.is_mask);
    (!has_other_masks).then_some(id)
}

// A rounded clip need not flatten a component set whose variants all sit
// inside its padding. Include child effects and keep the conservative raster
// fallback whenever the clip could actually hide some of the artwork.
fn children_clear_corners(doc: &Document, node: &Node, transform: Affine) -> bool {
    let Some(radius) = node.corners.uniform() else { return false };
    if node.corners.smoothing != 0.0 || !radius.is_finite() || radius <= 0.0 || radius * 2.0 >= node.width.min(node.height) {
        return false;
    }
    let Some(bounds) = doc.world_bounds(node.id) else { return false };
    let [sx, _, _, sy, ..] = transform.as_coeffs();
    let interior = bounds.inflate(-radius * sx, -radius * sy);
    node.children.iter().all(|&id| raster_bounds(doc, id).is_some_and(|child| child.intersect(interior) == child))
}

fn container_flattens(doc: &Document, node: &Node, root: bool, mask: Option<NodeId>) -> bool {
    let has_supported_kind = matches!(
        node.kind,
        NodeKind::Group
            | NodeKind::Frame
            | NodeKind::Component { .. }
            | NodeKind::Instance { .. }
            | NodeKind::ComponentSet { .. }
            | NodeKind::Section { .. }
    );
    let transform = doc.world_transform(node.id);
    let clip_needs_raster =
        node.clip && (!axis_aligned(transform) || (node.corners != Default::default() && !children_clear_corners(doc, node, transform)));
    let sibling_effect = node.children.iter().filter_map(|id| doc.node(*id)).any(|c| c.visible && ((c.is_mask && Some(c.id) != mask) || backdrop(c)));
    let cropped = node.clip
        && !root
        && doc
            .world_bounds(node.id)
            .is_some_and(|bounds| node.children.iter().filter_map(|&id| raster_bounds(doc, id)).any(|child| child.intersect(bounds) != child));
    !has_supported_kind || clip_needs_raster || sibling_effect || cropped
}

fn plan(doc: &Document, id: NodeId, root: bool, scale: f64, warnings: &mut Vec<Warning>) -> Result<Vec<Plan>, Error> {
    let node = doc.node(id).ok_or(Error::Target)?;
    if node.children.is_empty() {
        if matches!(node.kind, NodeKind::Group) || (matches!(node.kind, NodeKind::Frame) && !has_paint(node)) {
            return Ok(vec![Plan::Group { id, children: Vec::new(), mask: None, effects: None }]);
        }
        return Ok(vec![Plan::Pixels { id, background: false, editable: true }]);
    }
    let mask = group_mask(doc, node);
    let group_effects =
        if matches!(node.kind, NodeKind::Group) { LayerStyles::shadows(node, scale).and_then(|styles| styles.block(true)) } else { None };
    if container_flattens(doc, node, root, mask) || (node.effects.iter().any(|e| e.visible) && group_effects.is_none()) {
        warnings.push(Warning::new(&node.name, "The group was rendered as one pixel layer to keep its appearance"));
        return Ok(vec![Plan::Pixels { id, background: false, editable: false }]);
    }
    let mut children = Vec::new();
    if !matches!(node.kind, NodeKind::Group) && has_paint(node) {
        children.push(Plan::Pixels { id, background: true, editable: false });
    }
    for &child in node.children.iter().filter(|&&child| Some(child) != mask) {
        children.extend(plan(doc, child, false, scale, warnings)?);
    }
    if root && matches!(node.kind, NodeKind::Frame) && mask.is_none() && group_effects.is_none() && node.visible && node.opacity == 1.0 {
        Ok(children)
    } else {
        Ok(vec![Plan::Group { id, children, mask, effects: group_effects }])
    }
}

struct Export<'a> {
    doc: &'a Document,
    canvas: Rect,
    width: u32,
    height: u32,
    scale: f64,
    used: u64,
    text_index: i32,
    warnings: Vec<Warning>,
    group_styles: Vec<GroupStyle>,
}

impl Export<'_> {
    fn emit(&mut self, plans: &[Plan], builder: &mut PsdBuilder, next: &mut impl FnMut() -> Result<(), Error>) -> Result<(), Error> {
        for plan in plans {
            next()?;
            match plan {
                Plan::Group { id, children, mask, effects } => {
                    let node = self.doc.node(*id).ok_or(Error::Target)?;
                    let mut spec = GroupSpec::new(&node.name);
                    spec.opacity = opacity(node);
                    spec.visible = node.visible;
                    spec.blend_mode = psd::export_blend(node.blend, true);
                    builder.begin_group(spec);
                    self.emit(children, builder, next)?;
                    builder.end_group().map_err(|_| Error::Encode)?;
                    let mask = mask.map(|id| self.render_mask(id)).transpose()?;
                    self.group_styles.push(GroupStyle { effects: effects.clone(), mask });
                }
                Plan::Pixels { id, background, editable } => {
                    builder.push_layer(self.raster(*id, *background, *editable)?);
                }
            };
        }
        Ok(())
    }

    fn raster(&mut self, id: NodeId, is_background: bool, is_editable: bool) -> Result<LayerSpec, Error> {
        let node = self.doc.node(id).ok_or(Error::Target)?;
        let (base, mut blocks) = if is_editable { self.native_layer(node) } else { (None, Vec::new()) };
        let has_editable_geometry = blocks.iter().any(|block| matches!(&block.key, b"TySh" | b"vmsk"));
        let region = if let Some(layer) = base.as_ref() {
            raster_bounds(layer, id)
        } else if is_background {
            self.doc.world_bounds(id)
        } else {
            raster_bounds(self.doc, id)
        };
        let Some(bounds) = region
            .map(|r| pixel_region(r.intersect(self.canvas), self.width, self.height, self.scale))
            .filter(|b| b.is_finite() && b.width() > 0.0 && b.height() > 0.0)
        else {
            self.warnings.push(Warning::new(&node.name, "This layer has no pixels within the exported frame"));
            let mut empty = LayerSpec::new(&node.name, 0, 0, 1, 1, PixelData::Rgba8(vec![0; 4]));
            empty.visible = node.visible;
            empty.opacity = opacity(node);
            empty.blend_mode = psd::export_blend(node.blend, false);
            return Ok(empty);
        };
        let (w, h) = (bounds.width() as u32, bounds.height() as u32);
        self.charge_pixels(w, h)?;
        let pixels = self.layer_image(base.unwrap_or_else(|| self.doc.clone()), id, bounds, is_background)?;
        let name = if is_background { format!("{} — Background", node.name) } else { node.name.clone() };
        let mut spec = LayerSpec::new(name, bounds.x0 as i32, bounds.y0 as i32, pixels.width(), pixels.height(), rgba(&pixels));
        spec.opacity = if is_background { 255 } else { opacity(node) };
        spec.visible = is_background || node.visible;
        spec.blend_mode = psd::export_blend(if is_background { BlendMode::Normal } else { node.blend }, false);
        if is_editable {
            spec.extra_blocks.append(&mut blocks);
            self.warn_pixels(node, has_editable_geometry, !spec.extra_blocks.is_empty());
        }
        Ok(spec)
    }

    fn layer_image(&self, mut snapshot: Document, id: NodeId, pixels: Rect, is_background: bool) -> Result<Pixmap, Error> {
        let layer = snapshot.node_mut(id).ok_or(Error::Target)?;
        layer.visible = true;
        layer.opacity = 1.0;
        layer.blend = BlendMode::Normal;
        if is_background {
            layer.children.clear();
        }
        let area = Rect::new(pixels.x0 / self.scale, pixels.y0 / self.scale, pixels.x1 / self.scale, pixels.y1 / self.scale);
        render_area(&snapshot, &[id], area, self.scale).ok_or(Error::Render)
    }

    fn charge_pixels(&mut self, width: u32, height: u32) -> Result<(), Error> {
        self.used += u64::from(width) * u64::from(height);
        if self.used > MAX_TOTAL_PIXELS { Err(Error::Pixels) } else { Ok(()) }
    }

    fn render_mask(&mut self, id: NodeId) -> Result<MaskSpec, Error> {
        let mut document = self.doc.clone();
        document.node_mut(id).ok_or(Error::Target)?.is_mask = false;
        let bounds = raster_bounds(&document, id)
            .map(|bounds| pixel_region(bounds.intersect(self.canvas), self.width, self.height, self.scale))
            .filter(|bounds| bounds.width() > 0.0 && bounds.height() > 0.0)
            .unwrap_or(Rect::new(0.0, 0.0, 1.0, 1.0));
        self.charge_pixels(bounds.width() as u32, bounds.height() as u32)?;
        let pixels = render_area(&document, &[id], scale_rect(bounds, 1.0 / self.scale), self.scale).ok_or(Error::Render)?;
        let (left, top) = (bounds.x0 as i32, bounds.y0 as i32);
        let rect = MaskRect { left, top, right: left + pixels.width() as i32, bottom: top + pixels.height() as i32 };
        Ok(MaskSpec { rect, data: pixels.pixels().iter().map(|pixel| pixel.alpha()).collect(), default_color: 0, disabled: false })
    }

    fn native_layer(&mut self, node: &Node) -> (Option<Document>, Vec<psd::TaggedBlock>) {
        let Some(shadows) = LayerStyles::shadows(node, self.scale).filter(|_| !node.is_mask) else { return (None, Vec::new()) };
        let mut styles = shadows.clone();
        let editable = self.editable_geometry(node, &mut styles);
        let (base_color, mut blocks) = match editable {
            Some((color, blocks)) => (Some(color), blocks),
            None if !node.strokes.iter().any(painted) => {
                styles = shadows;
                (None, Vec::new())
            }
            None => return (None, Vec::new()),
        };
        let Some(style) = styles.block(false) else { return (None, blocks) };
        let mut document = self.doc.clone();
        let Some(layer) = document.node_mut(node.id) else { return (None, Vec::new()) };
        layer.effects.clear();
        if let Some(color) = base_color {
            layer.strokes.clear();
            layer.fills = vec![Paint::solid(color)];
        }
        blocks.push(style);
        (Some(document), blocks)
    }

    fn editable_geometry(&mut self, node: &Node, styles: &mut LayerStyles) -> Option<(Color, Vec<psd::TaggedBlock>)> {
        let world = self.doc.world_transform(node.id);
        let bounds = self.doc.world_bounds(node.id)?;
        // A PSD's canvas clips point text itself. Its typographic box often extends beyond the ink.
        if !matches!(node.kind, NodeKind::Text(_)) && bounds.intersect(self.canvas) != bounds {
            return None;
        }
        let stroke_scale = uniform_scale(world).map(|scale| scale * self.scale);
        let color = styles.shape(node, stroke_scale, axis_aligned(world))?;
        if let Some(shape) = simple_shape(node).filter(|_| axis_aligned(world)) {
            let b = Rect::new(bounds.x0 * self.scale, bounds.y0 * self.scale, bounds.x1 * self.scale, bounds.y1 * self.scale);
            return Some((color, psd::shape_blocks(shape, color, b, self.width, self.height)));
        }
        let blocks = text_blocks(node, world, color, self.text_index, self.scale, &mut self.warnings);
        if !blocks.is_empty() {
            self.text_index += 1;
        }
        (!blocks.is_empty()).then_some((color, blocks))
    }

    fn warn_pixels(&mut self, node: &Node, has_editable: bool, has_styles: bool) {
        let is_photo =
            matches!(node.kind, NodeKind::Rectangle) && node.fills.iter().filter(|p| painted(p)).any(|p| matches!(p.kind, PaintKind::Image(_)));
        if !has_editable && (!is_photo || (!has_styles && node.effects.iter().any(|e| e.visible)) || node.strokes.iter().any(painted)) {
            self.warnings.push(Warning::new(&node.name, "The layer was exported as pixels"));
        }
        if node.fills.iter().chain(&node.strokes).any(|p| match &p.kind {
            PaintKind::Image(image) if painted(p) => !self.doc.images.contains_key(&image.image),
            _ => false,
        }) {
            self.warnings.push(Warning::new(&node.name, "An image used by this layer is missing"));
        }
    }
}

fn opacity(node: &Node) -> u8 {
    (node.opacity.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn rgba(image: &Pixmap) -> PixelData {
    PixelData::Rgba8(
        image
            .pixels()
            .iter()
            .flat_map(|c| {
                let c = c.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect(),
    )
}

fn pixel_region(r: Rect, width: u32, height: u32, scale: f64) -> Rect {
    if !r.is_finite() || r.width() <= 0.0 || r.height() <= 0.0 {
        return Rect::ZERO;
    }
    Rect::new(
        (r.x0 * scale).floor().max(0.0),
        (r.y0 * scale).floor().max(0.0),
        (r.x1 * scale).ceil().min(f64::from(width)),
        (r.y1 * scale).ceil().min(f64::from(height)),
    )
}

fn scale_rect(bounds: Rect, scale: f64) -> Rect {
    Rect::new(bounds.x0 * scale, bounds.y0 * scale, bounds.x1 * scale, bounds.y1 * scale)
}

fn axis_aligned(xf: Affine) -> bool {
    let [a, b, c, d, _, _] = xf.as_coeffs();
    a > 0.0 && d > 0.0 && b.abs() < 1e-8 && c.abs() < 1e-8
}

fn uniform_scale(xf: Affine) -> Option<f64> {
    let [a, b, c, d, _, _] = xf.as_coeffs();
    let x = a.hypot(b);
    let y = c.hypot(d);
    (x > 0.0 && (x - y).abs() <= x * 1e-8 && (a * c + b * d).abs() <= x * y * 1e-8).then_some(x)
}

fn simple_shape(node: &Node) -> Option<Shape> {
    match node.kind {
        NodeKind::Rectangle if node.corners == Default::default() => Some(Shape::Rectangle),
        NodeKind::Ellipse { sweep, inner, .. } if sweep >= std::f64::consts::TAU - 1e-6 && inner == 0.0 => Some(Shape::Ellipse),
        _ => None,
    }
}

fn text_blocks(node: &Node, world: Affine, color: Color, index: i32, scale: f64, warnings: &mut Vec<Warning>) -> Vec<psd::TaggedBlock> {
    let Some(text) = node.kind.text().filter(|t| {
        !t.characters.is_empty()
            && t.characters.len() <= 65_536
            && t.path.is_none()
            && matches!(t.auto_resize, TextAutoResize::WidthAndHeight | TextAutoResize::None | TextAutoResize::Height)
            && t.list == Default::default()
            && t.paragraphs.iter().all(|paragraph| paragraph.list == Default::default())
    }) else {
        return Vec::new();
    };
    let mut font_fallback = false;
    let resolve = |family: &str, style: &str| {
        use figcraft_text::fontdb;
        let own = fontdb::face_identity(family, style).and_then(|face| face.postscript);
        font_fallback |= own.is_none();
        own.or_else(|| {
            let fallback = fontdb::stand_in_family(family, style)?;
            fontdb::face_identity(&fallback, style).and_then(|face| face.postscript)
        })
        .or_else(|| Some("ArialMT".into()))
    };
    let Some((x, y)) = text_anchor(node) else { return Vec::new() };
    let bounds = Rect::new(-x, -y, node.width - x, node.height - y);
    let transform = Affine::scale(scale) * world * Affine::translate((x, y));
    let block = psd::text_block(text, color, resolve, transform, bounds, index);
    if block.is_some()
        && (font_fallback
            || text.spans().iter().any(|(_, _, style)| {
                !style.variations.is_empty() || style.decoration_look.is_some() || matches!(style.case, TextCase::Lower | TextCase::Title)
            }))
    {
        warnings.push(Warning::new(&node.name, "Some formatting was simplified to keep the PSD text editable"));
    }
    block.into_iter().collect()
}

pub(super) fn text_anchor(node: &Node) -> Option<(f64, f64)> {
    let text = node.kind.text()?;
    let (layout, vertical_offset) = figcraft_text::layout_node(node)?;
    let line = layout.lines.first()?;
    let x = if text.auto_resize == TextAutoResize::WidthAndHeight {
        match text.align_h {
            TextAlignH::Center => line.x + line.width / 2.0,
            TextAlignH::Right => line.x + line.width,
            _ => line.x,
        }
    } else {
        0.0
    };
    Some((x, line.baseline + vertical_offset))
}
