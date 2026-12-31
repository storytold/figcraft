//! Native fixed-grid renderer for a **single resolved watchface sample** (not an HWT compiler).
//!
//! Explicit identities and mode are supplied by the trusted snapshot/binding caller. This module
//! does not infer roles from names, resolve variables, generate digit variants, or certify AOD.
//! Opaque cells are deliberately baked over the same static backing, not transparent glyphs.
//! For every accepted sample we compare isolated cell renders and recomposition to the actual
//! native full frame. A future multi-sample assembler must additionally prove unchanged backing,
//! cell placement, every legal digit combination, target budgets, and vendor import.
use super::{export_area, export_bytes_with};
use figcraft_doc::{Document, ExportColorProfile, ExportFormat, ExportSetting, Node, NodeGuid, NodeId, NodeKind};
use image::{ImageEncoder, RgbaImage};
use std::{collections::BTreeSet, io};

const SIDE: u32 = 466;
const SQUARE_GRID: (u32, u32) = (SIDE, SIDE);
// Authoring dimensions of the HWHD13 profile in the public resolution specification.
// https://developer.huawei.com/consumer/en/doc/content/resolution-version-0000001252603441/
const PORTRAIT_GRID: (u32, u32) = (408, 480);
const MAX_NODES: usize = 1024;
const MAX_DEPTH: usize = 32;
const MAX_JSON_BYTES: usize = 8 * 1024 * 1024;
const MAX_PNG_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleMode {
    Active,
    Aod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerIdentity {
    pub id: NodeId,
    pub guid: NodeGuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SampleRole {
    HourHigh,
    HourLow,
    MinuteHigh,
    MinuteLow,
    Colon,
}

/// Frame-relative pixels. Explicit stable cell extents are necessary for future digit variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelCell {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelCell {
    fn edges(self) -> Option<[u32; 4]> {
        let right = self.x.checked_add(self.width)?;
        let bottom = self.y.checked_add(self.height)?;
        (self.width > 0 && self.height > 0 && right <= SIDE && bottom <= SIDE).then_some([self.x, self.y, right, bottom])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellBinding {
    pub role: SampleRole,
    pub node: LayerIdentity,
    pub cell: PixelCell,
}

pub struct RenderedFrameSample {
    pub mode: SampleMode,
    pub frame: LayerIdentity,
    /// Native 1× sRGB PNG (not vendor preview artwork).
    pub png: Vec<u8>,
}

pub struct RenderedOpaqueCell {
    pub binding: CellBinding,
    /// Lossless crop of native sRGB pixels, intentionally including its opaque static backing.
    pub png: Vec<u8>,
}

pub struct RenderedOpaqueSample {
    pub preview: RenderedFrameSample,
    pub background_png: Vec<u8>,
    pub cells: Vec<RenderedOpaqueCell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResourceRenderError {
    Budget,
    Identity(NodeId),
    Unsupported(NodeId),
    FontUnavailable(NodeId),
    FontChanged,
    FrameGeometry,
    Bindings,
    CellGeometry(SampleRole),
    NativeExport(String),
    Png(String),
    TransparentCell(SampleRole),
    CellParity(SampleRole),
    FrameParity,
}

type Result<T> = std::result::Result<T, ResourceRenderError>;

fn lookup(doc: &Document, key: LayerIdentity) -> Result<&Node> {
    doc.node(key.id).filter(|node| !key.guid.is_zero() && node.guid == key.guid).ok_or(ResourceRenderError::Identity(key.id))
}

struct BoundedJson(usize);

impl io::Write for BoundedJson {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.checked_add(bytes.len()).filter(|n| *n <= MAX_JSON_BYTES).ok_or_else(|| io::Error::other("watchface document budget"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn settings(bounding_box: bool) -> ExportSetting {
    ExportSetting {
        format: ExportFormat::Png,
        contents_only: true,
        include_bounding_box: bounding_box,
        color_profile: ExportColorProfile::Srgb,
        ..Default::default()
    }
}

fn translation(node: &Node) -> bool {
    let [a, b, c, d, x, y] = node.transform.as_coeffs();
    [a, b, c, d] == [1., 0., 0., 1.] && x.is_finite() && y.is_finite() && x.abs() <= 1_000_000. && y.abs() <= 1_000_000.
}

fn supported_paints(node: &Node) -> bool {
    use figcraft_doc::color::{Paint, PaintKind};
    let supported = |p: &Paint| matches!(&p.kind, PaintKind::Solid { .. } | PaintKind::Gradient(_));
    node.fills.iter().chain(&node.strokes).all(supported)
        && match &node.kind {
            NodeKind::Vector { network } => network.regions.iter().filter_map(|r| r.fills.as_ref()).flatten().all(supported),
            NodeKind::Text(t) => {
                std::iter::once(&t.style).chain(t.runs.iter().map(|run| &run.style)).filter_map(|style| style.fills.as_ref()).flatten().all(supported)
            }
            _ => true,
        }
}

// Native PNG parity is meaningless if the requested glyphs were not actually drawn.
// Reject missing, substituted or unshaped text instead of emitting only its background.
// This narrow first path intentionally admits only single-style ordinary text.
fn validate_text_font(node: &Node) -> Result<()> {
    let NodeKind::Text(t) = &node.kind else {
        return Ok(());
    };
    if !node.visible || t.characters.trim().is_empty() {
        return Ok(());
    }
    if t.characters.len() > 512 || !t.runs.is_empty() || t.path.is_some() {
        return Err(ResourceRenderError::Unsupported(node.id));
    }
    let face = figcraft_text::find_face(&t.style.font_family, &t.style.font_style).ok_or(ResourceRenderError::FontUnavailable(node.id))?;
    if !face.family.eq_ignore_ascii_case(&t.style.font_family) || !face.style.eq_ignore_ascii_case(&t.style.font_style) {
        return Err(ResourceRenderError::FontUnavailable(node.id));
    }
    let (layout, _) = figcraft_text::layout_node(node).ok_or(ResourceRenderError::FontUnavailable(node.id))?;
    let chars: Vec<char> = t.characters.chars().collect();
    if layout.glyphs.is_empty()
        || layout.truncated
        || layout.on_path.is_some()
        || layout.glyphs.iter().any(|g| g.face.id != face.id || g.gid == 0 || g.char_start >= g.char_end || g.char_end > chars.len())
        || chars.iter().enumerate().any(|(i, c)| !c.is_whitespace() && !layout.glyphs.iter().any(|g| g.char_start <= i && i < g.char_end))
    {
        return Err(ResourceRenderError::FontUnavailable(node.id));
    }
    Ok(())
}

fn validate_frame(doc: &Document, page: NodeId, key: LayerIdentity, grids: &[(u32, u32)]) -> Result<(u32, u32)> {
    // Deliberately restrict this first native path to bounded vector/text documents. JSON counts
    // serialized metadata only; this is not a claim to bound every renderer allocation.
    if !doc.images.is_empty() || doc.ids().take(MAX_NODES + 1).count() > MAX_NODES {
        return Err(ResourceRenderError::Budget);
    }
    serde_json::to_writer(BoundedJson(0), doc).map_err(|_| ResourceRenderError::Budget)?;
    let frame = lookup(doc, key)?;
    let actual_page = doc.node(page).filter(|p| p.is_page() && doc.pages.contains(&page)).ok_or(ResourceRenderError::Identity(page))?;
    if !matches!(&frame.kind, NodeKind::Frame)
        || frame.parent != Some(page)
        || actual_page.children.iter().filter(|id| **id == key.id).count() != 1
        || !frame.visible
        || !translation(frame)
    {
        return Err(ResourceRenderError::FrameGeometry);
    }
    let dimensions = grids
        .iter()
        .copied()
        .find(|&(width, height)| frame.width == f64::from(width) && frame.height == f64::from(height))
        .ok_or(ResourceRenderError::FrameGeometry)?;
    // Bounded walk, rejecting malformed links, cycles, live motion and context effects. Do not
    // silently render unsupported widgets, instances, masks, code/shader paints or media.
    let mut seen = BTreeSet::new();
    let mut stack = vec![(key.id, page, 0)];
    while let Some((id, parent, depth)) = stack.pop() {
        if depth > MAX_DEPTH || !seen.insert(id) || seen.len() > MAX_NODES {
            return Err(ResourceRenderError::Budget);
        }
        let n = doc.node(id).ok_or(ResourceRenderError::Identity(id))?;
        let supported_kind = matches!(
            &n.kind,
            NodeKind::Frame
                | NodeKind::Group
                | NodeKind::Rectangle
                | NodeKind::Ellipse { .. }
                | NodeKind::Polygon { .. }
                | NodeKind::Star { .. }
                | NodeKind::Line
                | NodeKind::Vector { .. }
                | NodeKind::Text(_)
        );
        if !supported_kind
            || n.parent != Some(parent)
            || !n.motion.is_empty()
            || n.is_mask
            || n.repeat.is_some()
            || !n.effects.is_empty()
            || !n.width.is_finite()
            || !n.height.is_finite()
            || !(0. ..=4096.).contains(&n.width)
            || !(0. ..=4096.).contains(&n.height)
            || !n.transform.as_coeffs().iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.)
            || n.children.len() > MAX_NODES
            || !supported_paints(n)
        {
            return Err(ResourceRenderError::Unsupported(id));
        }
        validate_text_font(n)?;
        stack.extend(n.children.iter().map(|child| (*child, id, depth + 1)));
        if stack.len() > MAX_NODES {
            return Err(ResourceRenderError::Budget);
        }
    }
    Ok(dimensions)
}

fn decode_native(png: &[u8], dimensions: (u32, u32)) -> Result<RgbaImage> {
    if png.len() > MAX_PNG_BYTES {
        return Err(ResourceRenderError::Budget);
    }
    // Input is only our own bounded native renderer output, never user-supplied PNG bytes.
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|e| ResourceRenderError::Png(e.to_string()))?.to_rgba8();
    if image.dimensions() != dimensions {
        return Err(ResourceRenderError::FrameGeometry);
    }
    Ok(image)
}

fn native_png(doc: &Document, id: NodeId, dimensions: (u32, u32)) -> Result<Vec<u8>> {
    let setting = settings(true);
    let prepared = doc.for_export();
    let area = export_area(&prepared, &[id], &setting).ok_or(ResourceRenderError::FrameGeometry)?;
    let frame = prepared.node(id).ok_or(ResourceRenderError::FrameGeometry)?;
    let [a, b, c, d, x, y] = prepared.world_transform(id).as_coeffs();
    let (width, height) = (f64::from(dimensions.0), f64::from(dimensions.1));
    // Check the exact local dimensions and forward-translated corners. Subtracting
    // two floating-point page coordinates can perturb an otherwise exact size.
    if frame.width != width
        || frame.height != height
        || [a, b, c, d] != [1., 0., 0., 1.]
        || !x.is_finite()
        || !y.is_finite()
        || [area.x0, area.y0, area.x1, area.y1] != [x, y, x + width, y + height]
    {
        return Err(ResourceRenderError::FrameGeometry);
    }
    let bytes = export_bytes_with(doc, &[id], &setting, 1.0).map_err(|e| ResourceRenderError::NativeExport(e.to_string()))?;
    decode_native(&bytes, dimensions)?;
    Ok(bytes)
}

/// Render a single explicit frame of an already-resolved immutable snapshot at native
/// 466×466 or 408×480 pixels. This alone does not enable portrait cell/ZIP export or
/// certify a vendor format. No mutable session, path, clipboard, plugin or vendor access.
pub fn render_watchface_frame(doc: &Document, page: NodeId, frame: LayerIdentity, mode: SampleMode) -> Result<RenderedFrameSample> {
    let dimensions = validate_frame(doc, page, frame, &[SQUARE_GRID, PORTRAIT_GRID])?;
    let generation = figcraft_text::layout_generation();
    let png = native_png(doc, frame.id, dimensions)?;
    if figcraft_text::layout_generation() != generation {
        return Err(ResourceRenderError::FontChanged);
    }
    Ok(RenderedFrameSample { mode, frame, png })
}

fn encode_cell(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // Pixels came from an explicit native sRGB export. The crop is untagged sRGB, not P3/ICC.
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
        .map_err(|e| ResourceRenderError::Png(e.to_string()))?;
    if bytes.len() > MAX_PNG_BYTES {
        return Err(ResourceRenderError::Budget);
    }
    Ok(bytes)
}

fn crop(img: &RgbaImage, cell: PixelCell) -> RgbaImage {
    image::imageops::crop_imm(img, cell.x, cell.y, cell.width, cell.height).to_image()
}

/// Render opaque baked cells, comparing every isolated native sample and exact RGBA composition.
/// This accepts a subset of the five roles for native QA; it is **not** yet a complete time kit.
/// The caller owns semantic mode/time/role proof, glyph values, complete variants and packaging.
pub fn render_opaque_watchface_cells(
    doc: &Document,
    page: NodeId,
    frame: LayerIdentity,
    mode: SampleMode,
    bindings: &[CellBinding],
) -> Result<RenderedOpaqueSample> {
    if bindings.is_empty() || bindings.len() > 5 {
        return Err(ResourceRenderError::Bindings);
    }
    // Cell geometry and the current resource kit are still square-only.
    let dimensions = validate_frame(doc, page, frame, &[SQUARE_GRID])?;
    let generation = figcraft_text::layout_generation();
    let prepared = doc.for_export();
    let root_area = export_area(&prepared, &[frame.id], &settings(true)).ok_or(ResourceRenderError::FrameGeometry)?;
    let mut roles = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    let mut rects: Vec<[u32; 4]> = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let node = lookup(doc, binding.node)?;
        if !roles.insert(binding.role)
            || !nodes.insert(binding.node.id)
            || node.parent != Some(frame.id)
            || !node.children.is_empty()
            || !node.visible
        {
            return Err(ResourceRenderError::Bindings);
        }
        let [x, y, right, bottom] = binding.cell.edges().ok_or(ResourceRenderError::CellGeometry(binding.role))?;
        if rects.iter().any(|[a, b, c, d]| x < *c && right > *a && y < *d && bottom > *b) {
            return Err(ResourceRenderError::CellGeometry(binding.role));
        }
        let paint = export_area(&prepared, &[binding.node.id], &settings(false)).ok_or(ResourceRenderError::CellGeometry(binding.role))?;
        let coords = [paint.x0 - root_area.x0, paint.y0 - root_area.y0, paint.x1 - root_area.x0, paint.y1 - root_area.y0];
        if !coords.iter().all(|n| n.is_finite())
            || coords[0] < f64::from(x)
            || coords[1] < f64::from(y)
            || coords[2] > f64::from(right)
            || coords[3] > f64::from(bottom)
        {
            return Err(ResourceRenderError::CellGeometry(binding.role));
        }
        rects.push([x, y, right, bottom]);
    }
    let png = native_png(doc, frame.id, dimensions)?;
    let full = decode_native(&png, dimensions)?;
    let mut detached = doc.clone();
    for binding in bindings {
        detached.node_mut(binding.node.id).ok_or(ResourceRenderError::Identity(binding.node.id))?.visible = false;
    }
    let background_png = native_png(&detached, frame.id, dimensions)?;
    let background = decode_native(&background_png, dimensions)?;
    let mut reconstructed = background.clone();
    let mut cells = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let selected = detached.node_mut(binding.node.id).ok_or(ResourceRenderError::Identity(binding.node.id))?;
        selected.visible = true;
        let isolated = decode_native(&native_png(&detached, frame.id, dimensions)?, dimensions)?;
        detached.node_mut(binding.node.id).ok_or(ResourceRenderError::Identity(binding.node.id))?.visible = false;
        let patch = crop(&isolated, binding.cell);
        // Opaque baking intentionally avoids alpha-rounding / double-composition differences on
        // vendor runtimes. A transparent or translucent cell is *not* representable here.
        if !patch.pixels().all(|p| p.0[3] == 255) {
            return Err(ResourceRenderError::TransparentCell(binding.role));
        }
        if patch == crop(&background, binding.cell) || patch != crop(&full, binding.cell) {
            return Err(ResourceRenderError::CellParity(binding.role));
        }
        // All pixels outside this explicit cell must remain the same as static backing.
        let mut expected = background.clone();
        let (x, y) = (i64::from(binding.cell.x), i64::from(binding.cell.y));
        image::imageops::overlay(&mut expected, &patch, x, y);
        if expected != isolated {
            return Err(ResourceRenderError::CellParity(binding.role));
        }
        image::imageops::overlay(&mut reconstructed, &patch, x, y);
        cells.push(RenderedOpaqueCell { binding: *binding, png: encode_cell(&patch)? });
    }
    if reconstructed != full {
        return Err(ResourceRenderError::FrameParity);
    }
    if figcraft_text::layout_generation() != generation {
        return Err(ResourceRenderError::FontChanged);
    }
    Ok(RenderedOpaqueSample { preview: RenderedFrameSample { mode, frame, png }, background_png, cells })
}

#[cfg(test)]
#[path = "watchface_resources_tests.rs"]
mod tests;
