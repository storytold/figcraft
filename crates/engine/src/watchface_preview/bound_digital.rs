//! Narrow centered bound digital preview: explicit identity, direct scalar bindings and detached native layout.
//! This is not a device renderer, a source editor, or an export implementation.
use super::core::{Candidate, Capabilities, DigitalFormat, FaceMode, LayerId, Mode, PointMilli, Preview, Role, Time};
use super::{NodeKey, PreviewError, geometry, lookup};
use crate::cmd::lists::{BoundList, list_binding};
use figcraft_doc::color::BlendMode;
use figcraft_doc::{
    AutoLayout, ChildLayout, CollectionId, ContentAlign, CrossAlign, Document, LayoutMode, LetterSpacing, LineHeight, ListStyle, MainAlign, ModeId,
    Node, NodeId, NodeKind, Sizing, StyleKind, TextAutoResize, VariableType, VariableValue,
};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundDigitalError {
    Budget,
    Identity(PreviewError),
    Unsupported { node: NodeId, field: &'static str },
    InvalidBinding { node: NodeId, field: &'static str },
    Normalization,
    ChangedOutside(NodeId),
    ChangedDocument,
}

pub struct ResolvedBoundDigitalSnapshot {
    pub document: Arc<Document>,
    pub root: NodeKey,
    pub text: NodeKey,
    pub role: Role,
    pub mode: Mode,
    pub root_modes: BTreeMap<CollectionId, ModeId>,
    pub text_modes: BTreeMap<CollectionId, ModeId>,
}

fn unsupported(node: &Node, field: &'static str) -> BoundDigitalError {
    BoundDigitalError::Unsupported { node: node.id, field }
}

fn invalid(node: &Node, field: &'static str) -> BoundDigitalError {
    BoundDigitalError::InvalidBinding { node: node.id, field }
}

// Do not use native fallback semantics here: a missing mode or alias must fail closed.
fn direct<'a>(
    doc: &'a Document,
    n: &Node,
    field: &'static str,
    key: &str,
    kind: VariableType,
    context: &BTreeMap<CollectionId, ModeId>,
    used: &mut BTreeMap<CollectionId, ModeId>,
) -> Result<&'a VariableValue, BoundDigitalError> {
    let fail = || invalid(n, field);
    let key = n.bound.get(key).ok_or_else(fail)?;
    let mut vars = doc.variables.variables.iter().filter(|v| &v.id == key);
    let v = vars.next().ok_or_else(fail)?;
    if vars.next().is_some() || v.kind != kind || v.extends.is_some() || !v.overrides.is_empty() {
        return Err(fail());
    }
    let mut cols = doc.variables.collections.iter().filter(|c| c.id == v.collection);
    let c = cols.next().ok_or_else(fail)?;
    if cols.next().is_some() || c.extends.is_some() {
        return Err(fail());
    }
    // A one-mode collection has exactly one possible value. A multi-mode collection
    // requires an explicit inherited/own context; do not silently pick its first mode.
    let chosen = match context.get(&c.id) {
        Some(id) => id,
        None if c.modes.len() == 1 => c.default_mode().ok_or_else(fail)?,
        None => return Err(fail()),
    };
    if c.modes.iter().filter(|m| &m.id == chosen).count() != 1 {
        return Err(fail());
    }
    let val = v.values.get(chosen).ok_or_else(fail)?;
    used.insert(c.id.clone(), chosen.clone());
    Ok(val)
}

fn number(
    doc: &Document,
    n: &Node,
    field: &'static str,
    cached: f64,
    context: &BTreeMap<CollectionId, ModeId>,
    used: &mut BTreeMap<CollectionId, ModeId>,
) -> Result<(), BoundDigitalError> {
    match direct(doc, n, field, field, VariableType::Number, context, used)? {
        VariableValue::Number(x) if x.is_finite() && *x > 0.0 && *x <= geometry::MAX_DIM && *x == cached => Ok(()),
        _ => Err(invalid(n, field)),
    }
}

// The editor's native spellings identify the same first solid fill. Refuse
// ambiguous documents instead of picking a binding by map order.
fn first_fill_binding(n: &Node) -> Option<&str> {
    let mut keys = n.bound.keys().map(String::as_str).filter(|k| list_binding(k) == Some((BoundList::Fills, 0, "color")));
    let key = keys.next()?;
    keys.next().is_none().then_some(key)
}

fn fill(
    doc: &Document,
    n: &Node,
    key: &str,
    context: &BTreeMap<CollectionId, ModeId>,
    used: &mut BTreeMap<CollectionId, ModeId>,
) -> Result<(), BoundDigitalError> {
    let VariableValue::Color(c) = direct(doc, n, "fill", key, VariableType::Color, context, used)? else {
        return Err(invalid(n, "fill"));
    };
    let [p] = n.fills.as_slice() else {
        return Err(invalid(n, "fill"));
    };
    if ![c.r, c.g, c.b].iter().all(|x| x.is_finite() && (0.0..=1.0).contains(x))
        || c.a != 1.0
        || p.opacity != 1.0
        || p.color_alpha != 1.0
        || !p.visible
        || !p.show_in_export
        || p.blend != BlendMode::Normal
        || p.solid_color() != Some(*c)
    {
        return Err(invalid(n, "fill"));
    }
    Ok(())
}

fn simple(n: &Node) -> bool {
    n.visible
        && n.opacity == 1.0
        && n.blend == BlendMode::PassThrough
        && n.repeat.is_none()
        && !n.is_mask
        && n.prop_refs.is_empty()
        && n.motion.is_empty()
        && n.strokes.is_empty()
        && n.effects.is_empty()
        && n.source.is_none()
        && n.scale_factor == 1.0
        && n.board.is_none()
        && n.markdown.is_none()
        && n.interactions.is_empty()
        && n.overrides.is_empty()
        && n.transform.as_coeffs()[..4] == [1.0, 0.0, 0.0, 1.0]
        && geometry::validate_size([n.width, n.height]).is_ok()
        && geometry::validate_matrix(n.transform.as_coeffs()).is_ok()
}

fn child_constraints(n: &Node, sizing: Sizing) -> bool {
    n.child_layout == ChildLayout { sizing_h: sizing, sizing_v: sizing, ..ChildLayout::default() }
}

#[derive(Clone, Copy)]
enum Profile {
    Round,
    Portrait,
}

fn box_fits_dial(root: &Node, text: &Node, profile: Profile) -> bool {
    let m = text.transform.as_coeffs();
    // Centering tolerates native layout rounding. Clipping never does.
    let inside = |x: f64, y: f64| match profile {
        Profile::Round => (x - root.width / 2.0).hypot(y - root.height / 2.0) <= root.width / 2.0,
        Profile::Portrait => (0.0..=root.width).contains(&x) && (0.0..=root.height).contains(&y),
    };
    const EPS: f64 = 0.01;
    geometry::validate_size([text.width, text.height]).is_ok()
        && geometry::validate_matrix(m).is_ok()
        && m[..4] == [1.0, 0.0, 0.0, 1.0]
        && (m[4] + text.width / 2.0 - root.width / 2.0).abs() < EPS
        && (m[5] + text.height / 2.0 - root.height / 2.0).abs() < EPS
        && [m[4], m[4] + text.width].into_iter().all(|x| [m[5], m[5] + text.height].into_iter().all(|y| inside(x, y)))
}

fn valid_sample(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && [0, 1, 3, 4].iter().all(|&i| b[i].is_ascii_digit())
        && (b[0] - b'0') * 10 + (b[1] - b'0') < 24
        && (b[3] - b'0') * 10 + (b[4] - b'0') < 60
}

// Limit serialized model data before cloning or deep tree validation; the output vector
// cannot exceed this cap. serde traversal itself is not a general hostile-input parser.
const MAX_SNAPSHOT_JSON_BYTES: usize = 8 * 1024 * 1024;
struct BoundedJson {
    bytes: Vec<u8>,
    exceeded: bool,
}
impl Write for BoundedJson {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_SNAPSHOT_JSON_BYTES.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(io::Error::other("watch snapshot metadata budget"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn bounded_json(doc: &Document) -> Result<Vec<u8>, BoundDigitalError> {
    let mut out = BoundedJson { bytes: Vec::new(), exceeded: false };
    match serde_json::to_writer(&mut out, doc) {
        Ok(()) => Ok(out.bytes),
        Err(_) if out.exceeded => Err(BoundDigitalError::Budget),
        Err(_) => Err(BoundDigitalError::ChangedDocument),
    }
}

pub fn resolve_centered_bound_digital_snapshot(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    time: Time,
    mode: Mode,
) -> Result<ResolvedBoundDigitalSnapshot, BoundDigitalError> {
    resolve(source, page, root, text, time, mode, Profile::Round)
}

/// Preview a centered HH:MM layer in an explicitly bound 408 × 480 frame with square corners.
pub fn resolve_portrait_bound_digital_snapshot(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    time: Time,
    mode: Mode,
) -> Result<ResolvedBoundDigitalSnapshot, BoundDigitalError> {
    resolve(source, page, root, text, time, mode, Profile::Portrait)
}

fn resolve(
    source: &Arc<Document>,
    page: NodeId,
    root: NodeKey,
    text: NodeKey,
    time: Time,
    mode: Mode,
    profile: Profile,
) -> Result<ResolvedBoundDigitalSnapshot, BoundDigitalError> {
    if source.node_count() > super::MAX_DOCUMENT_NODES
        || !source.images.is_empty()
        || source.published.is_some()
        || source.styles.len() > super::MAX_STYLES
        || source.variables.variables.len() > 2048
        || source.variables.collections.len() > 128
    {
        return Err(BoundDigitalError::Budget);
    }
    // Check serialized nested payload before clone/normalization. Embedded image and
    // separately serialized published library payloads are already excluded above.
    drop(bounded_json(source.as_ref())?);
    if !source.kind.is_design() || !source.validate().is_empty() {
        return Err(BoundDigitalError::Identity(PreviewError::InvalidRoot));
    }
    let r = lookup(source, root).map_err(BoundDigitalError::Identity)?;
    let t = lookup(source, text).map_err(BoundDigitalError::Identity)?;
    if !matches!(&r.kind, NodeKind::Frame)
        || r.parent != Some(page)
        || !source.pages.contains(&page)
        || !source.node(page).is_some_and(|p| p.is_page() && p.children.iter().filter(|&&id| id == root.id).count() == 1)
    {
        return Err(BoundDigitalError::Identity(PreviewError::InvalidRoot));
    }
    if r.children.as_slice() != [text.id] || t.parent != Some(root.id) || !t.children.is_empty() {
        return Err(unsupported(r, "children"));
    }
    let Some(root_fill_key) =
        first_fill_binding(r).filter(|_| r.bound.len() == 4 && ["width", "height", "cornerRadius"].iter().all(|k| r.bound.contains_key(*k)))
    else {
        return Err(unsupported(r, "bindings"));
    };
    let Some(text_fill_key) = first_fill_binding(t).filter(|_| t.bound.len() == 1) else {
        return Err(unsupported(t, "bindings"));
    };
    let shape_matches = match profile {
        Profile::Round => r.width == r.height && r.corners.uniform() == Some(r.width / 2.0),
        Profile::Portrait => r.width == 408.0 && r.height == 480.0 && r.corners.radii == [0.0; 4],
    };
    if !simple(r)
        || !r.clip
        || !r.styles.is_empty()
        || !child_constraints(r, Sizing::Fixed)
        || !shape_matches
        || r.corners.smoothing != 0.0
        || !r.corners.style.is_round()
    {
        return Err(unsupported(r, "frame"));
    }
    let centered = AutoLayout {
        mode: LayoutMode::Horizontal,
        wrap: false,
        gap: 0.0,
        padding: [0.0; 4],
        main_align: MainAlign::Center,
        cross_align: CrossAlign::Center,
        content_align: ContentAlign::Auto,
        ..AutoLayout::default()
    };
    if r.layout.as_ref() != Some(&centered) {
        return Err(unsupported(r, "layout"));
    }
    let data = t.kind.text().ok_or_else(|| unsupported(t, "text"))?;
    if !simple(t)
        || t.layout.is_some()
        || !child_constraints(t, Sizing::Hug)
        || !box_fits_dial(r, t, profile)
        || t.styles.fill.is_some()
        || t.styles.stroke.is_some()
        || t.styles.effect.is_some()
        || t.styles.grid.is_some()
        || t.styles.text != data.style.style_id
        || !valid_sample(&data.characters)
        || data.auto_resize != TextAutoResize::WidthAndHeight
        || !data.runs.is_empty()
        || !data.paragraphs.is_empty()
        || data.list != ListStyle::None
        || data.path.is_some()
        || data.saved_breaks.is_some()
        || data.saved_size.is_some()
        || data.style.fills.is_some()
        || data.style.link.is_some()
        || data.style.mention.is_some()
        || !data.style.font_size.is_finite()
        || !(0.0 < data.style.font_size && data.style.font_size <= geometry::MAX_DIM)
        || !data.style.variations.values().all(|x| x.is_finite())
        || ![data.paragraph_spacing, data.paragraph_indent, data.list_spacing].iter().all(|x| x.is_finite())
        || !match data.style.line_height {
            LineHeight::Auto => true,
            LineHeight::Pixels(x) | LineHeight::Percent(x) => x.is_finite() && x > 0.0 && x <= geometry::MAX_DIM,
        }
        || !match data.style.letter_spacing {
            LetterSpacing::Pixels(x) | LetterSpacing::Percent(x) => x.is_finite() && x.abs() <= geometry::MAX_DIM,
        }
    {
        return Err(unsupported(t, "text"));
    }
    if let Some(id) = &t.styles.text {
        let mut matches = source.styles.iter().filter(|s| &s.id == id);
        let s = matches.next().ok_or_else(|| unsupported(t, "style"))?;
        if matches.next().is_some() || !s.bound.is_empty() || !matches!(&s.kind, StyleKind::Text { .. }) {
            return Err(unsupported(t, "style"));
        }
    }
    let mut root_modes = BTreeMap::new();
    let mut text_modes = BTreeMap::new();
    let root_context = source.modes_for(root.id);
    let text_context = source.modes_for(text.id);
    number(source, r, "width", r.width, &root_context, &mut root_modes)?;
    number(source, r, "height", r.height, &root_context, &mut root_modes)?;
    match profile {
        Profile::Round => number(source, r, "cornerRadius", r.width / 2.0, &root_context, &mut root_modes)?,
        Profile::Portrait => {
            let radius = direct(source, r, "cornerRadius", "cornerRadius", VariableType::Number, &root_context, &mut root_modes)?;
            if !matches!(radius, VariableValue::Number(x) if *x == 0.0) {
                return Err(invalid(r, "cornerRadius"));
            }
        }
    }
    fill(source, r, root_fill_key, &root_context, &mut root_modes)?;
    fill(source, t, text_fill_key, &text_context, &mut text_modes)?;

    let role = Role::Digital(DigitalFormat::HourMinute);
    let zero = PointMilli { x: 0, y: 0 };
    let candidate = Candidate { layer_id: LayerId::from_u64(text.id.0), role: Some(role), pivot: zero, anchor: zero };
    let preview = Preview::bind(&[candidate], Capabilities { seconds: false, aod: true, battery: false, steps: false }, FaceMode::Digital)
        .map_err(|e| BoundDigitalError::Identity(PreviewError::Bind(e)))?;
    let sample = preview
        .frame(time, mode)
        .map_err(|e| BoundDigitalError::Identity(PreviewError::Frame(e)))?
        .digital
        .ok_or_else(|| unsupported(t, "time"))?
        .text();

    // Normalize only a detached copy. Catch a native normalizer panic before any output is returned.
    let mut shown = source.as_ref().clone();
    shown.take_dirty();
    let edit = |doc: &mut Document| -> Result<(), BoundDigitalError> {
        let data = doc.node_mut(text.id).and_then(|n| n.kind.text_mut()).ok_or(BoundDigitalError::Normalization)?;
        data.replace_range(0, data.characters.chars().count(), &sample);
        Ok(())
    };
    edit(&mut shown)?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::normalize(&mut shown, source.as_ref())))
        .map_err(|_| BoundDigitalError::Normalization)?;
    let result = shown.node(text.id).ok_or(BoundDigitalError::Normalization)?;
    if !box_fits_dial(r, result, profile) || result.kind.text().is_none_or(|x| x.characters != sample) {
        return Err(BoundDigitalError::Normalization);
    }
    // Build an independent expected model: never reuse the editor's replace_range path.
    // Its normalize() can modify formatting; only literal characters may be different.
    let mut expected = source.as_ref().clone();
    let e = expected.node_mut(text.id).ok_or(BoundDigitalError::Normalization)?;
    e.kind.text_mut().ok_or(BoundDigitalError::Normalization)?.characters = sample.clone();
    // Re-measure the independently constructed sample, using the same native font engine
    // but not the normalizer's observed dimensions. This proves native consistency,
    // not pixel fidelity or a guarantee that the requested physical font is installed.
    let (w, h) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| figcraft_text::auto_size(e)))
        .map_err(|_| BoundDigitalError::Normalization)?
        .ok_or(BoundDigitalError::Normalization)?;
    if !geometry::validate_size([w, h]).is_ok() || (result.width - w).abs() > 1e-6 || (result.height - h).abs() > 1e-6 {
        return Err(BoundDigitalError::Normalization);
    }
    // Actual centered translation and all actual corners were checked above. Only now
    // accept measured values within the upstream normalizer's 1e-6 tolerance.
    e.width = result.width;
    e.height = result.height;
    e.transform = result.transform;
    for n in expected.nodes() {
        if shown.node(n.id) != Some(n) {
            return Err(BoundDigitalError::ChangedOutside(n.id));
        }
    }
    // Node/Paint equality may ignore serialized provenance; compare both native equality and
    // serialized metadata. No source edit, revision, undo or mutable reference is returned.
    if shown != expected || bounded_json(&shown)? != bounded_json(&expected)? {
        return Err(BoundDigitalError::ChangedDocument);
    }
    Ok(ResolvedBoundDigitalSnapshot { document: Arc::new(shown), root, text, role, mode, root_modes, text_modes })
}
// Append inside bound_digital.rs only after restoring the reviewed candidate. No external data.
#[cfg(test)]
mod review_boundary_tests {
    use super::*;
    use figcraft_doc::TextData;
    use figcraft_geom::Affine;

    #[test]
    fn actual_corners_touch_only_at_exact_center_and_never_exceed_radius() {
        let root = Node::new(NodeId(1), NodeKind::Frame, "synthetic dial", 100., 100.);
        let mut text = Node::new(NodeId(2), NodeKind::Text(TextData::new("08:15").into()), "synthetic text", 80., 60.);
        text.transform = Affine::translate((10., 20.));
        assert!(box_fits_dial(&root, &text, Profile::Round));
        text.transform = Affine::translate((10.009, 20.009));
        assert!(!box_fits_dial(&root, &text, Profile::Round));
    }

    #[test]
    fn serialized_nested_payload_limit_is_independent_of_node_count() {
        let mut d = Document::new("synthetic");
        assert!(bounded_json(&d).is_ok());
        d.name = "x".repeat(MAX_SNAPSHOT_JSON_BYTES + 1);
        assert!(matches!(bounded_json(&d), Err(BoundDigitalError::Budget)));
    }
}
