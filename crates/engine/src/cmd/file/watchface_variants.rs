//! Strict collection from native normalized HH:MM samples. Opaque baked cells only; no HWT.
//! The supplied minute set is explicit. Even complete per-role variants only prove independence
//! across the minutes actually rendered. A 1440-minute observed set is exhaustive for HH:MM only.
use super::watchface_resources::{LayerIdentity, PixelCell, ResourceRenderError, SampleMode, SampleRole, render_watchface_frame};
use crate::watchface_preview::{
    NodeKey,
    bound_digital::{
        BoundDigitalError, ResolvedBoundDigitalSnapshot, resolve_centered_bound_digital_snapshot, resolve_portrait_bound_digital_snapshot,
    },
    core::{DigitalFormat, Mode, Role, Time},
};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::{Rect, Shape};
use image::{ImageEncoder, RgbaImage};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const SIDE: u32 = 466;

#[derive(Clone, Copy)]
enum NativeGrid {
    Round,
    Portrait,
}
impl NativeGrid {
    fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Round => (SIDE, SIDE),
            Self::Portrait => (408, 480),
        }
    }
}
const MAX_PNG: usize = 4 * 1024 * 1024;
const ROLES: [SampleRole; 5] = [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow];
const COUNTS: [u8; 5] = [3, 10, 1, 6, 10];

/// Role identities are explicit, not inferred from names or image segmentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeSlot {
    pub role: SampleRole,
    pub cell: PixelCell,
}

pub struct TimeVariant {
    pub slot: TimeSlot,
    pub value: u8,
    pub png: Vec<u8>,
    pub samples: u16,
}
pub struct NativeTimeKit {
    pub frame: LayerIdentity,
    pub text: LayerIdentity,
    pub mode: SampleMode,
    pub background_png: Vec<u8>,
    pub variants: Vec<TimeVariant>,
    /// Exactly the supplied, successfully rendered minute indices. No interpolation.
    pub observed_minutes: Vec<u16>,
    pub exhaustive_hhmm: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariantError {
    Inputs,
    Geometry(SampleRole),
    Missing(SampleRole, u8),
    Font,
    Glyph(SampleRole),
    Resolve(BoundDigitalError),
    Render(ResourceRenderError),
    Png(String),
    BackgroundParity,
    Transparent(SampleRole),
    Invisible(SampleRole, u8),
    VariantParity(SampleRole, u8),
    Ambiguous(SampleRole),
    FrameParity,
}
type Result<T> = std::result::Result<T, VariantError>;
fn values(minute: u16) -> [u8; 5] {
    let h = minute / 60;
    let m = minute % 60;
    [(h / 10) as u8, (h % 10) as u8, 0, (m / 10) as u8, (m % 10) as u8]
}
fn validate_slots(grid: NativeGrid, slots: &[PixelCell; 5]) -> Result<()> {
    let (width, height) = grid.dimensions();
    let mut right = 0;
    for (i, s) in slots.iter().enumerate() {
        let end = s.x.checked_add(s.width).filter(|x| *x <= width);
        if s.width == 0 || s.height == 0 || s.x < right || s.y.checked_add(s.height).is_none_or(|y| y > height) || end.is_none() {
            return Err(VariantError::Geometry(ROLES[i]));
        }
        right = end.ok_or(VariantError::Geometry(ROLES[i]))?;
    }
    Ok(())
}
#[cfg(test)]
fn validate_inputs(slots: &[PixelCell; 5], minutes: &[u16]) -> Result<()> {
    validate_inputs_for(NativeGrid::Round, slots, minutes)
}
fn validate_inputs_for(grid: NativeGrid, slots: &[PixelCell; 5], minutes: &[u16]) -> Result<()> {
    validate_slots(grid, slots)?;
    if minutes.is_empty() || minutes.len() > 1440 {
        return Err(VariantError::Inputs);
    }
    let mut times = BTreeSet::new();
    let mut counts = [[0u16; 10]; 5];
    for &m in minutes {
        if m >= 1440 || !times.insert(m) {
            return Err(VariantError::Inputs);
        }
        for (i, v) in values(m).into_iter().enumerate() {
            counts[i][v as usize] += 1;
        }
    }
    // Each distinct glyph has at least two different real time contexts. This is a sampling
    // requirement, not a proof for any other context.
    for (i, &n) in COUNTS.iter().enumerate() {
        for v in 0..n {
            if counts[i][v as usize] < 2 {
                return Err(VariantError::Missing(ROLES[i], v));
            }
        }
    }
    Ok(())
}
fn crop(img: &RgbaImage, c: PixelCell) -> RgbaImage {
    image::imageops::crop_imm(img, c.x, c.y, c.width, c.height).to_image()
}
fn decode_for(grid: NativeGrid, png: &[u8]) -> Result<RgbaImage> {
    // Only internal native PNG output. No external PNG parsing surface.
    if png.len() > MAX_PNG {
        return Err(VariantError::Inputs);
    }
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|e| VariantError::Png(e.to_string()))?.to_rgba8();
    if img.dimensions() != grid.dimensions() {
        return Err(VariantError::FrameParity);
    }
    Ok(img)
}
fn encode(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgba8)
        .map_err(|e| VariantError::Png(e.to_string()))?;
    if bytes.len() > MAX_PNG {
        return Err(VariantError::Inputs);
    }
    Ok(bytes)
}
struct Collector {
    grid: NativeGrid,
    slots: [PixelCell; 5],
    background: RgbaImage,
    variants: BTreeMap<(usize, u8), (RgbaImage, u16)>,
}
impl Collector {
    #[cfg(test)]
    fn new(slots: [PixelCell; 5], background: RgbaImage) -> Self {
        Self::new_for(NativeGrid::Round, slots, background).unwrap()
    }
    fn new_for(grid: NativeGrid, slots: [PixelCell; 5], background: RgbaImage) -> Result<Self> {
        validate_slots(grid, &slots)?;
        if background.dimensions() != grid.dimensions() {
            return Err(VariantError::FrameParity);
        }
        Ok(Self { grid, slots, background, variants: BTreeMap::new() })
    }
    fn observe(&mut self, minute: u16, full: &RgbaImage) -> Result<()> {
        if full.dimensions() != self.grid.dimensions() {
            return Err(VariantError::FrameParity);
        }
        let mut rebuilt = self.background.clone();
        // Stage all five patches and counts. Nothing is committed until full-frame parity succeeds.
        let mut staged = Vec::with_capacity(5);
        for (i, v) in values(minute).into_iter().enumerate() {
            let cell = self.slots[i];
            let patch = crop(full, cell);
            if !patch.pixels().all(|p| p.0[3] == 255) {
                return Err(VariantError::Transparent(ROLES[i]));
            }
            if patch == crop(&self.background, cell) {
                return Err(VariantError::Invisible(ROLES[i], v));
            }
            let count = match self.variants.get(&(i, v)) {
                Some((previous, count)) => {
                    if previous != &patch {
                        return Err(VariantError::VariantParity(ROLES[i], v));
                    }
                    count.checked_add(1).ok_or(VariantError::Inputs)?
                }
                None => 1,
            };
            image::imageops::overlay(&mut rebuilt, &patch, i64::from(cell.x), i64::from(cell.y));
            staged.push(((i, v), (patch, count)));
        }
        if &rebuilt != full {
            return Err(VariantError::FrameParity);
        }
        self.variants.extend(staged);
        Ok(())
    }
    fn finish(self) -> Result<Vec<TimeVariant>> {
        for (i, &n) in COUNTS.iter().enumerate() {
            for v in 0..n {
                let (p, c) = self.variants.get(&(i, v)).ok_or(VariantError::Missing(ROLES[i], v))?;
                if *c < 2 {
                    return Err(VariantError::Missing(ROLES[i], v));
                }
                for u in 0..v {
                    if self.variants.get(&(i, u)).is_some_and(|(q, _)| q == p) {
                        return Err(VariantError::Ambiguous(ROLES[i]));
                    }
                }
            }
        }
        self.variants
            .into_iter()
            .map(|((i, v), (p, samples))| {
                Ok(TimeVariant { slot: TimeSlot { role: ROLES[i], cell: self.slots[i] }, value: v, png: encode(&p)?, samples })
            })
            .collect()
    }
}

/// The one source of frame-local ink bounds. Visit in order so a rejected slot still
/// short-circuits before checking subsequent glyphs, as in the original collector.
pub(super) fn visit_glyph_bounds(
    doc: &Document,
    text: NodeKey,
    expected: &str,
    face: &Arc<figcraft_text::Face>,
    mut visit: impl FnMut(usize, Rect) -> Result<()>,
) -> Result<()> {
    let prep = doc.for_export();
    let n = prep.node(text.id).filter(|n| n.guid == text.guid).ok_or(VariantError::Inputs)?;
    let td = n.kind.text().filter(|t| t.characters == expected).ok_or(VariantError::Inputs)?;
    if td.style.font_family != face.family || td.style.font_style != face.style || !td.style.variations.is_empty() {
        return Err(VariantError::Font);
    }
    let (layout, dy) = figcraft_text::layout_node(n).ok_or(VariantError::Font)?;
    if layout.truncated || layout.lines.len() != 1 || !layout.decorations.is_empty() || layout.on_path.is_some() || layout.glyphs.len() != 5 {
        return Err(VariantError::Font);
    }
    let m = n.transform.as_coeffs();
    if m[..4] != [1.0, 0.0, 0.0, 1.0] || !m[4].is_finite() || !m[5].is_finite() || !dy.is_finite() {
        return Err(VariantError::Inputs);
    }
    // Each explicit slot has exactly one actual glyph cluster from the exact requested face,
    // ordered left-to-right. No fallback face, ligatures, hidden glyphs or guessed positions.
    for (i, g) in layout.glyphs.iter().enumerate() {
        let c = char::from(*expected.as_bytes().get(i).ok_or(VariantError::Inputs)?);
        // First supported kit requires the nominal cmap glyph from the exact face. Reject
        // alternates, variable coordinates, or substitutions rather than guessing provenance.
        if !Arc::ptr_eq(&g.face, face)
            || !face.has_char(c)
            || g.gid == 0
            || g.gid != face.glyph_for(c)
            || !g.coords.is_empty()
            || g.rtl
            || g.char_start != i
            || g.char_end != i + 1
        {
            return Err(VariantError::Glyph(ROLES[i]));
        }
        let bbox = g.path().bounding_box();
        let [x0, y0, x1, y1] = [bbox.x0 + m[4], bbox.y0 + m[5] + dy, bbox.x1 + m[4], bbox.y1 + m[5] + dy];
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) || x0 >= x1 || y0 >= y1 {
            return Err(VariantError::Geometry(ROLES[i]));
        }
        visit(i, Rect::new(x0, y0, x1, y1))?;
    }
    Ok(())
}

pub(super) fn verify_layout(doc: &Document, text: NodeKey, slots: &[PixelCell; 5], expected: &str, face: &Arc<figcraft_text::Face>) -> Result<()> {
    visit_glyph_bounds(doc, text, expected, face, |i, Rect { x0, y0, x1, y1 }| {
        let s = slots[i];
        if x0 < f64::from(s.x) || y0 < f64::from(s.y) || x1 > f64::from(s.x + s.width) || y1 > f64::from(s.y + s.height) {
            return Err(VariantError::Geometry(ROLES[i]));
        }
        Ok(())
    })
}

pub(super) fn resolve_minute(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    mode: SampleMode,
    minute: u16,
) -> Result<(ResolvedBoundDigitalSnapshot, String)> {
    resolve_minute_for(NativeGrid::Round, source, page, root, text, mode, minute)
}

fn resolve_minute_for(
    grid: NativeGrid,
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    mode: SampleMode,
    minute: u16,
) -> Result<(ResolvedBoundDigitalSnapshot, String)> {
    let actual_mode = match mode {
        SampleMode::Active => Mode::Active,
        SampleMode::Aod => Mode::Aod,
    };
    let hh = minute / 60;
    let mm = minute % 60;
    let time = Time::new(i64::from(hh), i64::from(mm), 0, 0).map_err(|_| VariantError::Inputs)?;
    let resolved = match grid {
        NativeGrid::Round => resolve_centered_bound_digital_snapshot(source, page, root, text, time, actual_mode),
        NativeGrid::Portrait => resolve_portrait_bound_digital_snapshot(source, page, root, text, time, actual_mode),
    }
    .map_err(VariantError::Resolve)?;
    if resolved.root != root || resolved.text != text || resolved.mode != actual_mode || resolved.role != Role::Digital(DigitalFormat::HourMinute) {
        return Err(VariantError::Inputs);
    }
    Ok((resolved, format!("{hh:02}:{mm:02}")))
}

/// Resolve each supplied local minute from a single immutable source using the hardened bound
/// digital resolver, then draw each native frame AND its hidden-text backing. No external bitmap
/// or detached caller-provided samples can masquerade as source proof. This only supports the
/// hardened centered direct-child single-text case; geometry or font ambiguity fails closed.
/// Up to 1440 samples; expensive synchronous native work, schedule off the UI thread.
pub fn collect_native_hhmm_variants(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    mode: SampleMode,
    slots: &[TimeSlot],
    minutes: &[u16],
) -> Result<NativeTimeKit> {
    collect_native_hhmm_variants_for(NativeGrid::Round, source, page, (root, text), mode, slots, minutes)
}

/// Collect opaque HH:MM cells from an explicitly selected 408 × 480 portrait source.
/// The existing round collector remains separate; this is not HWT packaging or device proof.
pub fn collect_native_portrait_hhmm_variants(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    mode: SampleMode,
    slots: &[TimeSlot],
    minutes: &[u16],
) -> Result<NativeTimeKit> {
    collect_native_hhmm_variants_for(NativeGrid::Portrait, source, page, (root, text), mode, slots, minutes)
}

fn collect_native_hhmm_variants_for(
    grid: NativeGrid,
    source: &Arc<Document>,
    page: NodeId,
    (root, text): (NodeKey, NodeKey),
    mode: SampleMode,
    slots: &[TimeSlot],
    minutes: &[u16],
) -> Result<NativeTimeKit> {
    let mut map = BTreeMap::new();
    for s in slots {
        if map.insert(s.role, s.cell).is_some() {
            return Err(VariantError::Inputs);
        }
    }
    if map.len() != 5 {
        return Err(VariantError::Inputs);
    }
    let ordered: Vec<PixelCell> = ROLES.iter().map(|r| map.get(r).copied().ok_or(VariantError::Inputs)).collect::<Result<_>>()?;
    let cells: [PixelCell; 5] = ordered.try_into().map_err(|_| VariantError::Inputs)?;
    validate_inputs_for(grid, &cells, minutes)?;
    let n = source.node(text.id).filter(|n| n.guid == text.guid && !text.guid.is_zero()).ok_or(VariantError::Inputs)?;
    let td = n.kind.text().ok_or(VariantError::Font)?;
    let face = figcraft_text::db()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .find(&td.style.font_family, &td.style.font_style)
        .filter(|f| f.family == td.style.font_family && f.style == td.style.font_style)
        .ok_or(VariantError::Font)?;
    if !("0123456789:".chars().all(|c| face.has_char(c))) {
        return Err(VariantError::Font);
    }
    let generation = figcraft_text::layout_generation();
    let frame = LayerIdentity { id: root.id, guid: root.guid };
    let mut collector: Option<Collector> = None;
    let mut background_png = Vec::new();
    for &minute in minutes {
        let (resolved, expected) = resolve_minute_for(grid, source, page, root, text, mode, minute)?;
        verify_layout(&resolved.document, text, &cells, &expected, &face)?;
        let rendered = render_watchface_frame(&resolved.document, page, frame, mode).map_err(VariantError::Render)?;
        let full = decode_for(grid, &rendered.png)?;
        let mut blank = resolved.document.as_ref().clone();
        blank.node_mut(text.id).ok_or(VariantError::Inputs)?.visible = false;
        let bg = render_watchface_frame(&blank, page, frame, mode).map_err(VariantError::Render)?;
        let backing = decode_for(grid, &bg.png)?;
        if let Some(c) = &collector {
            if c.background != backing {
                return Err(VariantError::BackgroundParity);
            }
        } else {
            background_png = bg.png;
            collector = Some(Collector::new_for(grid, cells, backing)?);
        }
        collector.as_mut().ok_or(VariantError::Inputs)?.observe(minute, &full)?;
        if figcraft_text::layout_generation() != generation {
            return Err(VariantError::Font);
        }
    }
    let current_face = figcraft_text::db()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .find(&td.style.font_family, &td.style.font_style)
        .ok_or(VariantError::Font)?;
    if !Arc::ptr_eq(&face, &current_face) || figcraft_text::layout_generation() != generation {
        return Err(VariantError::Font);
    }
    let variants = collector.ok_or(VariantError::Inputs)?.finish()?;
    Ok(NativeTimeKit {
        frame,
        text: LayerIdentity { id: text.id, guid: text.guid },
        mode,
        background_png,
        variants,
        observed_minutes: minutes.to_vec(),
        exhaustive_hhmm: minutes.len() == 1440,
    })
}
#[cfg(test)]
#[path = "watchface_variants_tests.rs"]
mod tests;
