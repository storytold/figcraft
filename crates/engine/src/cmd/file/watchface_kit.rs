//! Stage A native opaque 24-hour HH:MM reference kit, not a vendor HWT writer.
//! Every resource is collected from the same immutable source and actual native renderer.
//! This deliberately returns ZIP bytes only; a caller must revalidate its session stamp
//! before using the existing approved atomic file-save path.
use super::watchface_resources::{PixelCell, SampleMode, SampleRole};
use super::watchface_variants::{NativeTimeKit, TimeSlot, VariantError, collect_native_hhmm_variants};
use crate::watchface_preview::NodeKey;
use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    sync::Arc,
};

const SIDE: u32 = 466;
const MAX_SOURCE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESOURCE_BYTES: usize = 4 * 1024 * 1024;
const MAX_TOTAL_RESOURCE_BYTES: usize = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
const MAX_ARCHIVE_BYTES: usize = 32 * 1024 * 1024;
const ROLES: [SampleRole; 5] = [SampleRole::HourHigh, SampleRole::HourLow, SampleRole::Colon, SampleRole::MinuteHigh, SampleRole::MinuteLow];
const COUNTS: [u8; 5] = [3, 10, 1, 6, 10];

pub struct WatchfaceKitFace {
    pub mode: SampleMode,
    pub root: NodeKey,
    pub text: NodeKey,
    pub slots: Vec<TimeSlot>,
}
pub struct WatchfaceKitArchive {
    pub bytes: Vec<u8>,
    pub source_sha256: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchfaceKitError {
    UnknownTarget,
    StaleSource,
    Mode,
    Identity,
    Geometry,
    Budget,
    Font,
    Native(VariantError),
    Archive(String),
    ChangedSource,
}
type Result<T> = std::result::Result<T, WatchfaceKitError>;

struct HashWriter {
    hash: Sha256,
    bytes: usize,
    exceeded: bool,
}
impl Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Some(n) = self.bytes.checked_add(buf.len()).filter(|n| *n <= MAX_SOURCE_BYTES) else {
            self.exceeded = true;
            return Err(io::Error::other("watchface source metadata budget"));
        };
        self.hash.update(buf);
        self.bytes = n;
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn source_provenance(doc: &Document) -> Result<(String, usize)> {
    let mut w = HashWriter { hash: Sha256::new(), bytes: 0, exceeded: false };
    if let Err(e) = serde_json::to_writer(&mut w, doc) {
        return Err(if w.exceeded { WatchfaceKitError::Budget } else { WatchfaceKitError::Archive(e.to_string()) });
    }
    Ok((format!("{:x}", w.hash.finalize()), w.bytes))
}
fn mode_name(mode: SampleMode) -> &'static str {
    match mode {
        SampleMode::Active => "active",
        SampleMode::Aod => "aod",
    }
}
fn role_name(role: SampleRole) -> &'static str {
    match role {
        SampleRole::HourHigh => "hour_high",
        SampleRole::HourLow => "hour_low",
        SampleRole::Colon => "colon",
        SampleRole::MinuteHigh => "minute_high",
        SampleRole::MinuteLow => "minute_low",
    }
}
fn verify_identity(doc: &Document, page: NodeId, face: &WatchfaceKitFace) -> Result<()> {
    let p = doc.node(page).filter(|p| p.is_page() && doc.pages.contains(&page)).ok_or(WatchfaceKitError::Identity)?;
    let r = doc.node(face.root.id).filter(|n| !face.root.guid.is_zero() && n.guid == face.root.guid).ok_or(WatchfaceKitError::Identity)?;
    let t = doc.node(face.text.id).filter(|n| !face.text.guid.is_zero() && n.guid == face.text.guid).ok_or(WatchfaceKitError::Identity)?;
    if !matches!(&r.kind, NodeKind::Frame)
        || r.parent != Some(page)
        || p.children.iter().filter(|&&id| id == r.id).count() != 1
        || r.children.as_slice() != [t.id]
        || t.parent != Some(r.id)
        || !t.children.is_empty()
        || t.kind.text().is_none()
    {
        return Err(WatchfaceKitError::Identity);
    }
    if r.width != f64::from(SIDE) || r.height != f64::from(SIDE) {
        return Err(WatchfaceKitError::Geometry);
    }
    Ok(())
}
fn verify_slots(slots: &[TimeSlot]) -> Result<BTreeMap<SampleRole, PixelCell>> {
    let mut map = BTreeMap::new();
    if slots.len() != 5 {
        return Err(WatchfaceKitError::Geometry);
    }
    for v in slots {
        if map.insert(v.role, v.cell).is_some() {
            return Err(WatchfaceKitError::Geometry);
        }
    }
    let mut right = 0;
    for role in ROLES {
        let c = map.get(&role).ok_or(WatchfaceKitError::Geometry)?;
        if c.width == 0 || c.height == 0 || c.x < right || c.y.checked_add(c.height).is_none_or(|y| y > SIDE) {
            return Err(WatchfaceKitError::Geometry);
        }
        right = c.x.checked_add(c.width).filter(|x| *x <= SIDE).ok_or(WatchfaceKitError::Geometry)?;
    }
    Ok(map)
}
fn exact_face(doc: &Document, key: NodeKey) -> Result<Arc<figcraft_text::Face>> {
    let t = doc.node(key.id).and_then(|n| n.kind.text()).ok_or(WatchfaceKitError::Identity)?;
    let face = figcraft_text::find_face(&t.style.font_family, &t.style.font_style).ok_or(WatchfaceKitError::Font)?;
    if face.family != t.style.font_family
        || face.style != t.style.font_style
        || !t.style.variations.is_empty()
        || !"0123456789:".chars().all(|c| face.glyph_for(c) != 0)
    {
        return Err(WatchfaceKitError::Font);
    }
    Ok(face)
}
fn sample_count(role: SampleRole, value: u8) -> usize {
    match role {
        SampleRole::HourHigh => match value {
            0 | 1 => 600,
            2 => 240,
            _ => 0,
        },
        SampleRole::HourLow => match value {
            0..=3 => 180,
            4..=9 => 120,
            _ => 0,
        },
        SampleRole::Colon => {
            if value == 0 {
                1440
            } else {
                0
            }
        }
        SampleRole::MinuteHigh => {
            if value < 6 {
                240
            } else {
                0
            }
        }
        SampleRole::MinuteLow => {
            if value < 10 {
                144
            } else {
                0
            }
        }
    }
}
fn add_png(
    members: &mut BTreeMap<String, Vec<u8>>,
    total: &mut usize,
    path: String,
    png: Vec<u8>,
    cell: PixelCell,
    opaque: bool,
    role: &str,
    value: Option<u8>,
    samples: usize,
) -> Result<Value> {
    if png.is_empty() || png.len() > MAX_RESOURCE_BYTES || members.contains_key(&path) {
        return Err(WatchfaceKitError::Budget);
    }
    *total = total.checked_add(png.len()).filter(|n| *n <= MAX_TOTAL_RESOURCE_BYTES).ok_or(WatchfaceKitError::Budget)?;
    // Input solely internal collector output. Validate PNG dimensions before decoding.
    let reader = image::ImageReader::with_format(std::io::Cursor::new(&png), image::ImageFormat::Png);
    let (w, h) = reader.into_dimensions().map_err(|e| WatchfaceKitError::Archive(e.to_string()))?;
    if (w, h) != (cell.width, cell.height) || w == 0 || h == 0 || w > SIDE || h > SIDE {
        return Err(WatchfaceKitError::Geometry);
    }
    if opaque {
        let img =
            image::load_from_memory_with_format(&png, image::ImageFormat::Png).map_err(|e| WatchfaceKitError::Archive(e.to_string()))?.to_rgba8();
        if !img.pixels().all(|p| p.0[3] == 255) {
            return Err(WatchfaceKitError::Archive("non-opaque variant".into()));
        }
    }
    let meta = json!({"path":path,"sha256":format!("{:x}",Sha256::digest(&png)),"bytes":png.len(),
        "width":w,"height":h,"x":cell.x,"y":cell.y,"role":role,"value":value,"samples":samples,"opaque_cell":opaque});
    members.insert(path, png);
    Ok(meta)
}
fn collect_mode_manifest(
    kit: NativeTimeKit,
    spec: &WatchfaceKitFace,
    face: &figcraft_text::Face,
    slots: &BTreeMap<SampleRole, PixelCell>,
    members: &mut BTreeMap<String, Vec<u8>>,
    total: &mut usize,
) -> Result<Value> {
    if kit.mode != spec.mode
        || kit.frame.id != spec.root.id
        || kit.frame.guid != spec.root.guid
        || kit.text.id != spec.text.id
        || kit.text.guid != spec.text.guid
        || !kit.exhaustive_hhmm
        || kit.observed_minutes.len() != 1440
        || !kit.observed_minutes.iter().copied().eq(0..1440)
        || kit.variants.len() != 30
    {
        return Err(WatchfaceKitError::Identity);
    }
    let mode = mode_name(spec.mode);
    let mut resources = Vec::with_capacity(31);
    resources.push(add_png(
        members,
        total,
        format!("{mode}/background.png"),
        kit.background_png,
        PixelCell { x: 0, y: 0, width: SIDE, height: SIDE },
        false,
        "background",
        None,
        1440,
    )?);
    let mut seen = BTreeSet::new();
    for v in kit.variants {
        let role = v.slot.role;
        let expected = sample_count(role, v.value);
        if expected == 0 || usize::from(v.samples) != expected || !seen.insert((role, v.value)) || slots.get(&role) != Some(&v.slot.cell) {
            return Err(WatchfaceKitError::Geometry);
        }
        let name = role_name(role);
        resources.push(add_png(
            members,
            total,
            format!("{mode}/{name}/{:02}.png", v.value),
            v.png,
            v.slot.cell,
            true,
            name,
            Some(v.value),
            expected,
        )?);
    }
    for (i, role) in ROLES.iter().enumerate() {
        for value in 0..COUNTS[i] {
            if !seen.contains(&(*role, value)) {
                return Err(WatchfaceKitError::Geometry);
            }
        }
    }
    Ok(json!({"mode":mode,"role_assignment":"explicit_caller_selected","frame_id":spec.root.id.0,
        "frame_guid":spec.root.guid.to_string(),"text_id":spec.text.id.0,"text_guid":spec.text.guid.to_string(),
        "font":{"family":face.family,"style":face.style,"postscript":face.postscript,"version":face.version,
            "file_sha256":format!("{:x}",Sha256::digest(face.bytes.data())),"face_index":face.index,
            "vendor_font_certified":false},
        "observed_minutes":1440,"minute_range":"0..1439 inclusive","exhaustive_hhmm":true,
        "opaque_cell_mode":true,"resources":resources}))
}

fn verify_pair(source: &Document, page: NodeId, active: &WatchfaceKitFace, aod: &WatchfaceKitFace) -> Result<(String, usize)> {
    if active.mode != SampleMode::Active || aod.mode != SampleMode::Aod {
        return Err(WatchfaceKitError::Mode);
    }
    let keys = [active.root, active.text, aod.root, aod.text];
    if keys.iter().map(|k| k.id).collect::<BTreeSet<_>>().len() != keys.len()
        || keys.iter().map(|k| k.guid).collect::<BTreeSet<_>>().len() != keys.len()
    {
        return Err(WatchfaceKitError::Identity);
    }
    if source.node_count() > 4096 || !source.images.is_empty() || source.published.is_some() || source.styles.len() > 2048 {
        return Err(WatchfaceKitError::Budget);
    }
    let provenance = source_provenance(source)?;
    if !source.kind.is_design() || !source.validate().is_empty() {
        return Err(WatchfaceKitError::Identity);
    }
    verify_identity(source, page, active)?;
    verify_identity(source, page, aod)?;
    Ok(provenance)
}

/// Build an all-or-nothing Stage A ZIP. Both active/AOD must render all 1440 distinct
/// legal local minutes; no partial result, no caller-supplied resource data, no file I/O.
/// Long-running; call outside UI thread and recheck current session stamp before save.
pub fn build_watchface_kit_bytes(
    source: &Arc<Document>,
    current: &Arc<Document>,
    page: NodeId,
    target: &str,
    active: &WatchfaceKitFace,
    aod: &WatchfaceKitFace,
) -> Result<WatchfaceKitArchive> {
    if target != "HWHD09" {
        return Err(WatchfaceKitError::UnknownTarget);
    }
    if !Arc::ptr_eq(source, current) {
        return Err(WatchfaceKitError::StaleSource);
    }
    let provenance = verify_pair(source, page, active, aod)?;
    let active_slots = verify_slots(&active.slots)?;
    let aod_slots = verify_slots(&aod.slots)?;
    let active_font = exact_face(source, active.text)?;
    let aod_font = exact_face(source, aod.text)?;
    let generation = figcraft_text::layout_generation();
    let minutes: Vec<u16> = (0..1440).collect();
    let mut members = BTreeMap::new();
    let mut total = 0usize;
    let mut modes = Vec::with_capacity(2);
    for (spec, slots, font) in [(active, &active_slots, &active_font), (aod, &aod_slots, &aod_font)] {
        let kit =
            collect_native_hhmm_variants(source, page, spec.root, spec.text, spec.mode, &spec.slots, &minutes).map_err(WatchfaceKitError::Native)?;
        let observed_face = exact_face(source, spec.text)?;
        if !Arc::ptr_eq(font, &observed_face) || figcraft_text::layout_generation() != generation {
            return Err(WatchfaceKitError::Font);
        }
        modes.push(collect_mode_manifest(kit, spec, font, slots, &mut members, &mut total)?);
    }
    if members.len() != 62 {
        return Err(WatchfaceKitError::Geometry);
    }
    if source_provenance(source)? != provenance {
        return Err(WatchfaceKitError::ChangedSource);
    }
    if figcraft_text::layout_generation() != generation {
        return Err(WatchfaceKitError::Font);
    }
    let manifest = json!({"schema":"figcraft.watchface_kit.v1","stage":"A_NATIVE_REFERENCE","vendor_hwt":false,
        "target":target,"width":SIDE,"height":SIDE,"source_document_sha256":provenance.0,"source_document_json_bytes":provenance.1,
        "page_id":page.0,"clock_model":"24h_HHMM","resource_encoding":"sRGB_opaque_reference_cells",
        "vendor_validation":"not_performed","resource_bytes":total,"internal_budget_bytes":MAX_TOTAL_RESOURCE_BYTES,
        "modes":modes});
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| WatchfaceKitError::Archive(e.to_string()))?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(WatchfaceKitError::Budget);
    }
    // Fixed generated file names; all validation complete before one in-memory ZIP serialization.
    members.insert("manifest.json".into(), bytes);
    let bytes = figcraft_format::zip_files(members.iter().map(|(name, data)| (name.as_str(), data.as_slice())))
        .map_err(|e| WatchfaceKitError::Archive(e.to_string()))?;
    if bytes.len() > MAX_ARCHIVE_BYTES {
        return Err(WatchfaceKitError::Budget);
    }
    Ok(WatchfaceKitArchive { bytes, source_sha256: provenance.0 })
}

#[path = "watchface_suggestion.rs"]
pub mod suggestion;

#[cfg(test)]
#[path = "watchface_kit_tests.rs"]
mod tests;
