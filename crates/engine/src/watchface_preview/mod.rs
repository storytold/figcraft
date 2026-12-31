//! Explicit, read-only watch-face preview from one selected direct-child dial frame.
//! This is a display copy, not a command or a device/export implementation.
pub mod core;
pub mod geometry;
pub mod owner;
pub mod playback;

use self::core::{Candidate, Capabilities, FaceMode, FrameError, LayerId, Mode, PointMilli, Preview, PreviewData, Role};
use self::geometry::{Calibration, GeometryError};
use figcraft_doc::{Document, Node, NodeGuid, NodeId, NodeKind, TextAutoResize};
use figcraft_geom::Affine;
use std::sync::Arc;

const MAX_DOCUMENT_NODES: usize = 4096;
const MAX_IMAGES: usize = 256;
const MAX_STYLES: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeKey {
    pub id: NodeId,
    pub guid: NodeGuid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayerSpec {
    pub key: NodeKey,
    pub role: Role,
    pub pivot: PointMilli,
    pub anchor: PointMilli,
    /// Clockwise microdegrees of the hand as authored in the source. Required for hands;
    /// absent for fixed text. An explicit calibration, not a name- or box-based guess.
    pub authored_angle: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewError {
    Budget,
    InvalidRoot,
    MissingNode(NodeId),
    StaleNode(NodeId),
    StaleSource,
    UnsupportedNode(NodeId),
    MissingCalibration(NodeId),
    Geometry(NodeId, GeometryError),
    Bind(core::BindError),
    Frame(FrameError),
}

struct Prepared {
    key: NodeKey,
    visible: bool,
    calibration: Option<Calibration>,
}

pub struct PreviewPlan {
    source: Arc<Document>,
    root: NodeKey,
    page: NodeId,
    model: Preview,
    prepared: Vec<Prepared>,
}

fn lookup(doc: &Document, key: NodeKey) -> Result<&Node, PreviewError> {
    let node = doc.node(key.id).ok_or(PreviewError::MissingNode(key.id))?;
    if key.guid.is_zero() || node.guid != key.guid {
        return Err(PreviewError::StaleNode(key.id));
    }
    Ok(node)
}

fn plain(n: &Node) -> bool {
    n.layout.is_none() && n.repeat.is_none() && !n.is_mask && n.bound.is_empty() && n.prop_refs.is_empty() && n.motion.is_empty()
}

impl PreviewPlan {
    /// An explicit, caller-authorized set of role bindings. Do not scan sibling faces or infer
    /// calibration from layer names. All validation precedes any display-copy allocation.
    pub fn prepare(
        source: Arc<Document>,
        page: NodeId,
        root: NodeKey,
        specs: &[LayerSpec],
        capabilities: Capabilities,
        layout: FaceMode,
    ) -> Result<Self, PreviewError> {
        if specs.len() > core::MAX_CANDIDATES
            || source.node_count() > MAX_DOCUMENT_NODES
            || source.images.len() > MAX_IMAGES
            || source.styles.len() > MAX_STYLES
        {
            return Err(PreviewError::Budget);
        }
        let frame = lookup(&source, root)?;
        if !matches!(&frame.kind, NodeKind::Frame) || !plain(frame) || frame.parent != Some(page) || !source.node(page).is_some_and(Node::is_page) {
            return Err(PreviewError::InvalidRoot);
        }
        if frame.children.len() > core::MAX_CANDIDATES {
            return Err(PreviewError::Budget);
        }
        let dial_size = [frame.width, frame.height];
        geometry::validate_size(dial_size)
            .and_then(|()| geometry::validate_matrix(frame.transform.as_coeffs()))
            .map_err(|e| PreviewError::Geometry(root.id, e))?;
        let mut candidates = Vec::with_capacity(specs.len());
        let mut prepared = Vec::with_capacity(specs.len());
        for spec in specs {
            let node = lookup(&source, spec.key)?;
            let id = node.id;
            if node.parent != Some(root.id)
                || frame.children.iter().filter(|child| **child == id).count() != 1
                || !node.children.is_empty()
                || !plain(node)
            {
                return Err(PreviewError::UnsupportedNode(id));
            }
            let size = [node.width, node.height];
            let m = node.transform.as_coeffs();
            let calibration = match spec.role {
                Role::Hand(_) => {
                    // Initial supported primitives; a center-cap ellipse is not a rotating hand.
                    if !matches!(&node.kind, NodeKind::Rectangle | NodeKind::Vector { .. }) {
                        return Err(PreviewError::UnsupportedNode(id));
                    }
                    let angle = spec.authored_angle.ok_or(PreviewError::MissingCalibration(id))?;
                    Some(Calibration::new(m, spec.pivot, spec.anchor, angle, size, dial_size).map_err(|e| PreviewError::Geometry(id, e))?)
                }
                Role::Digital(_) | Role::Battery | Role::Steps => {
                    let t = node.kind.text().ok_or(PreviewError::UnsupportedNode(id))?;
                    if spec.authored_angle.is_some()
                        || t.auto_resize != TextAutoResize::None
                        || !t.runs.is_empty()
                        || !t.paragraphs.is_empty()
                        || t.characters.len() > 512
                        || t.characters.contains('\n')
                        || t.characters.contains('\r')
                    {
                        return Err(PreviewError::UnsupportedNode(id));
                    }
                    // Fixed text never moves. Validate the declared local pivot and face anchor,
                    // including that they correspond in the existing source transform.
                    Calibration::new(m, spec.pivot, spec.anchor, 0, size, dial_size).map_err(|e| PreviewError::Geometry(id, e))?;
                    None
                }
            };
            candidates.push(Candidate { layer_id: LayerId::from_u64(id.0), role: Some(spec.role), pivot: spec.pivot, anchor: spec.anchor });
            prepared.push(Prepared { key: spec.key, visible: node.visible, calibration });
        }
        let model = Preview::bind(&candidates, capabilities, layout).map_err(PreviewError::Bind)?;
        Ok(Self { source, root, page, model, prepared })
    }

    pub fn page(&self) -> NodeId {
        self.page
    }
    pub fn root(&self) -> NodeKey {
        self.root
    }

    fn layer(&self, id: LayerId) -> Result<&Prepared, PreviewError> {
        self.prepared.iter().find(|p| p.key.id.0 == id.get()).ok_or(PreviewError::MissingNode(NodeId(id.get())))
    }

    /// Render an evaluated document copy only if the caller still holds the exact source Arc.
    /// Source nodes, child order, document revisions, session undo, and other faces stay unchanged.
    /// This returns an ordinary read-only model copy; a consumer must still enforce owner stamps,
    /// visual bounds/overflow checks, and resource budgets before rendering.
    pub fn evaluate_copy(&self, current: &Arc<Document>, data: PreviewData, mode: Mode) -> Result<Arc<Document>, PreviewError> {
        if !Arc::ptr_eq(current, &self.source) {
            return Err(PreviewError::StaleSource);
        }
        let frame = self.model.frame_data(data, mode).map_err(PreviewError::Frame)?;
        let mut changes = Vec::new();
        for pose in frame.hands {
            let layer = self.layer(pose.layer_id)?;
            let id = layer.key.id;
            let cal = layer.calibration.ok_or(PreviewError::MissingCalibration(id))?;
            let visible = layer.visible && pose.visible;
            let transform = if visible { Some(Affine::new(cal.pose(pose.angle_microdeg).map_err(|e| PreviewError::Geometry(id, e))?)) } else { None };
            changes.push(Change::Hand { id, visible, transform });
        }
        if let Some(pose) = frame.digital {
            let layer = self.layer(pose.layer_id)?;
            changes.push(Change::Text { id: layer.key.id, visible: layer.visible, value: Some(pose.text()) });
        }
        if let Some(pose) = frame.battery {
            let layer = self.layer(pose.layer_id)?;
            changes.push(Change::Text { id: layer.key.id, visible: layer.visible && pose.visible, value: pose.value.map(|v| format!("{v}%")) });
        }
        if let Some(pose) = frame.steps {
            let layer = self.layer(pose.layer_id)?;
            changes.push(Change::Text { id: layer.key.id, visible: layer.visible && pose.visible, value: pose.value.map(|v| v.to_string()) });
        }
        let mut shown = (*self.source).clone();
        for change in changes {
            match change {
                Change::Hand { id, visible, transform } => {
                    let n = shown.node_mut(id).ok_or(PreviewError::MissingNode(id))?;
                    n.visible = visible;
                    if let Some(transform) = transform {
                        n.transform = transform;
                    }
                }
                Change::Text { id, visible, value } => {
                    let n = shown.node_mut(id).ok_or(PreviewError::MissingNode(id))?;
                    n.visible = visible;
                    if let Some(value) = value {
                        let t = n.kind.text_mut().ok_or(PreviewError::UnsupportedNode(id))?;
                        t.replace_range(0, t.char_count(), &value);
                    }
                }
            }
        }
        Ok(Arc::new(shown))
    }
}

enum Change {
    Hand { id: NodeId, visible: bool, transform: Option<Affine> },
    Text { id: NodeId, visible: bool, value: Option<String> },
}

#[cfg(test)]
mod tests {
    use self::core::{DigitalFormat, HandRole, Time};
    use super::*;
    use figcraft_doc::TextData;

    const CAPS: Capabilities = Capabilities { seconds: true, aod: true, battery: true, steps: true };
    fn key(doc: &Document, id: NodeId) -> NodeKey {
        NodeKey { id, guid: doc.node(id).unwrap().guid }
    }
    fn point(x: i32, y: i32) -> PointMilli {
        PointMilli { x, y }
    }

    #[test]
    fn evaluated_copy_preserves_source_order_sibling_and_calibrated_axle() {
        let mut doc = Document::new("watch preview test");
        let page = doc.first_page().unwrap();
        let dial = doc.create(page, NodeKind::Frame, "active", 25.0, 30.0, 200.0, 200.0).unwrap();
        let sibling = doc.create(page, NodeKind::Frame, "aod", 250.0, 30.0, 200.0, 200.0).unwrap();
        let hour = doc.create(dial, NodeKind::Rectangle, "hour", 90.0, 20.0, 20.0, 100.0).unwrap();
        let minute = doc.create(dial, NodeKind::Rectangle, "minute", 90.0, 20.0, 20.0, 100.0).unwrap();
        let other = doc.create(sibling, NodeKind::Rectangle, "hour", 90.0, 20.0, 20.0, 100.0).unwrap();
        doc.node_mut(hour).unwrap().transform = Affine::new([0.0, 1.0, -1.0, 0.0, 180.0, 90.0]);
        let spec = |id, role, authored_angle| LayerSpec {
            key: key(&doc, id),
            role: Role::Hand(role),
            pivot: point(10_000, 80_000),
            anchor: point(100_000, 100_000),
            authored_angle: Some(authored_angle),
        };
        let specs = [spec(hour, HandRole::Hour, 90_000_000), spec(minute, HandRole::Minute, 0)];
        let root = key(&doc, dial);
        let source = Arc::new(doc);
        let before = serde_json::to_string(source.as_ref()).unwrap();
        let order = source.node(dial).unwrap().children.clone();
        let plan = PreviewPlan::prepare(source.clone(), page, root, &specs, CAPS, FaceMode::Analog).unwrap();
        let data = PreviewData::new(Time::new(0, 0, 0, 0).unwrap(), None, None).unwrap();
        let rendered = plan.evaluate_copy(&source, data, Mode::Active).unwrap();
        assert!(!Arc::ptr_eq(&source, &rendered));
        assert_eq!(serde_json::to_string(source.as_ref()).unwrap(), before);
        assert_eq!(rendered.node(dial).unwrap().children, order);
        assert_eq!(rendered.node(other), source.node(other));
        let m = rendered.node(hour).unwrap().transform.as_coeffs();
        assert!((m[0] - 1.0).abs() < 1e-7 && (m[4] - 90.0).abs() < 1e-7 && (m[5] - 20.0).abs() < 1e-7);
        let other_source = Arc::new((*source).clone());
        assert!(matches!(plan.evaluate_copy(&other_source, data, Mode::Active), Err(PreviewError::StaleSource)));
    }

    #[test]
    fn digital_face_needs_no_hands_and_updates_fixed_text_only_on_copy() {
        let mut doc = Document::new("digital");
        let page = doc.first_page().unwrap();
        let dial = doc.create(page, NodeKind::Frame, "digital", 0.0, 0.0, 200.0, 200.0).unwrap();
        let mut text = TextData::new("12:00");
        text.auto_resize = TextAutoResize::None;
        let id = doc.create(dial, NodeKind::Text(text.into()), "clock", 20.0, 30.0, 160.0, 50.0).unwrap();
        let spec = LayerSpec {
            key: key(&doc, id),
            role: Role::Digital(DigitalFormat::HourMinuteSecond),
            pivot: point(0, 0),
            anchor: point(20_000, 30_000),
            authored_angle: None,
        };
        let root = key(&doc, dial);
        let source = Arc::new(doc);
        let plan = PreviewPlan::prepare(source.clone(), page, root, &[spec], CAPS, FaceMode::Digital).unwrap();
        let data = PreviewData::new(Time::new(23, 59, 59, 0).unwrap(), None, None).unwrap();
        let active = plan.evaluate_copy(&source, data, Mode::Active).unwrap();
        let aod = plan.evaluate_copy(&source, data, Mode::Aod).unwrap();
        assert_eq!(source.node(id).unwrap().kind.text().unwrap().characters, "12:00");
        assert_eq!(active.node(id).unwrap().kind.text().unwrap().characters, "23:59:59");
        assert_eq!(aod.node(id).unwrap().kind.text().unwrap().characters, "23:59");
        assert_eq!(active.node(id).unwrap().transform, source.node(id).unwrap().transform);
        let wrong = LayerSpec { key: NodeKey { guid: NodeGuid::ZERO, ..spec.key }, ..spec };
        assert!(matches!(PreviewPlan::prepare(source, page, root, &[wrong], CAPS, FaceMode::Digital), Err(PreviewError::StaleNode(_))));
    }
}

pub mod bound_digital;
#[cfg(test)]
mod bound_digital_tests;
