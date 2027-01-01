//! Nodes: one struct with the properties every node can have, and a kind with per-type data.

use crate::NodeId;
use crate::anim::motion::NodeMotion;
use crate::props::{
    AutoLayout, ChildLayout, Constraints, Corners, Effect, EffectKind, ExportSetting, LayoutGrid, SPREAD_MITER_LIMIT, Shadow, StrokeAlign, StrokeCap,
    StrokeProps,
};
use crate::proto::{Interaction, Overflow, ScrollPosition};
use crate::shared::Shared;
use crate::styles::{CollectionId, ModeId, StyleId, StyleRefs, VariableId};
use crate::text::TextData;
use crate::vector::VectorNetwork;
use figcraft_color::{BlendMode, Color, Paint};
use figcraft_geom::Affine;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Boolean operation of a boolean group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum BoolOp {
    #[default]
    Union,
    Subtract,
    Intersect,
    Exclude,
}

impl BoolOp {
    pub fn label(self) -> &'static str {
        match self {
            BoolOp::Union => "Union",
            BoolOp::Subtract => "Subtract",
            BoolOp::Intersect => "Intersect",
            BoolOp::Exclude => "Exclude",
        }
    }
}

/// A component property definition.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PropDef {
    Boolean {
        default: bool,
    },
    Text {
        default: String,
    },
    /// A nested instance's main; `preferred` components (or sets) are offered first when
    /// swapping it.
    InstanceSwap {
        default: NodeId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        preferred: Vec<NodeId>,
    },
    Variant {
        options: Vec<String>,
        default: String,
    },
    /// A frame (bound through `prop_refs["slot"]`) whose instances take any content of their own;
    /// `preferred` components are offered first when filling it.
    Slot {
        #[serde(default)]
        preferred: Vec<NodeId>,
        #[serde(default, skip_serializing_if = "SlotSettings::is_default")]
        settings: SlotSettings,
    },
}

/// What a slot takes and how it shows in instances ([`PropDef::Slot`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotSettings {
    /// The fewest layers an instance's slot content may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_items: Option<u32>,
    /// The most layers an instance's slot content may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u32>,
    /// Only instances of the preferred components (or of variants of preferred sets) may be put in
    /// (with none picked, nothing may).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preferred_only: bool,
    /// Instances outline the slot while it is empty, not only when selected.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_empty: bool,
    /// Layers put in fill the slot across its auto layout direction.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fill_items: bool,
}

impl SlotSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A component's properties in the order they show: the names in `order` first (as they were
/// made; renaming keeps the place), then any others by name (files from before the order was kept).
pub fn ordered_props<'a>(props: &'a BTreeMap<String, PropDef>, order: &[String]) -> Vec<(&'a String, &'a PropDef)> {
    let mut out: Vec<(&String, &PropDef)> = Vec::with_capacity(props.len());
    for (k, d) in order.iter().filter_map(|k| props.get_key_value(k)).chain(props.iter()) {
        if !out.iter().any(|(o, _)| *o == k) {
            out.push((k, d));
        }
    }
    out
}

/// What a node is, with per-type data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NodeKind {
    Page {
        #[serde(default = "page_bg")]
        background: Color,
        #[serde(default)]
        flows: Vec<crate::proto::Flow>,
        #[serde(default)]
        prototype: crate::proto::PrototypeSettings,
        /// The page chosen to open the file on for everyone (`page.setOpening`; at most one page):
        /// saving writes it as the document's `current_page` instead of the page the saver was viewing.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        opening: bool,
        /// The sound files the page's Motion timeline plays (see [`AudioTrack`](crate::anim::motion::AudioTrack)).
        #[serde(default, skip_serializing_if = "crate::anim::motion::no_audio", deserialize_with = "crate::anim::motion::read_audio")]
        audio: crate::anim::motion::PageAudio,
        /// The page is drawn as the system's own graphics draw it, which the app it was designed
        /// in used, where that differs from how FigCraft draws a design (see
        /// [`Document::system_drawing`](crate::Document::system_drawing)). Set by the import.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        system_drawing: bool,
    },
    Frame,
    Group,
    Section {
        #[serde(default)]
        contents_hidden: bool,
    },
    Rectangle,
    Ellipse {
        #[serde(default)]
        start: f64,
        #[serde(default = "tau")]
        sweep: f64,
        #[serde(default)]
        inner: f64,
    },
    Polygon {
        count: u32,
    },
    Star {
        count: u32,
        inner_ratio: f64,
    },
    Line,
    Vector {
        network: Shared<VectorNetwork>,
    },
    Text(Shared<TextData>),
    BooleanOp {
        op: BoolOp,
    },
    Component {
        #[serde(default)]
        description: String,
        #[serde(default)]
        props: BTreeMap<String, PropDef>,
        /// The order `props` show in, as they were made: see [`ordered_props`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        prop_order: Vec<String>,
    },
    ComponentSet {
        #[serde(default)]
        description: String,
    },
    Instance {
        component: NodeId,
        /// Values for the component's properties.
        #[serde(default)]
        props: BTreeMap<String, serde_json::Value>,
    },
    Slice,
}

fn page_bg() -> Color {
    Color::DEFAULT_PAGE
}

fn tau() -> f64 {
    std::f64::consts::TAU
}

/// How a mask layer masks the layers above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum MaskType {
    /// The mask's rendered alpha (soft edges, gradients, opacity).
    #[default]
    Alpha,
    /// The mask's outline geometry, fully opaque (fills and opacity don't matter).
    Vector,
    /// The mask's brightness: white shows, black hides.
    Luminance,
}

impl MaskType {
    pub const ALL: [MaskType; 3] = [MaskType::Alpha, MaskType::Vector, MaskType::Luminance];
    pub fn is_alpha(&self) -> bool {
        *self == MaskType::Alpha
    }
    pub fn id(self) -> &'static str {
        match self {
            MaskType::Alpha => "alpha",
            MaskType::Vector => "vector",
            MaskType::Luminance => "luminance",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            MaskType::Alpha => "Alpha",
            MaskType::Vector => "Vector",
            MaskType::Luminance => "Luminance",
        }
    }
}

/// Handoff status of a frame or section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DevStatus {
    #[default]
    None,
    ReadyForDev,
    Completed,
}

impl DevStatus {
    pub const ALL: [DevStatus; 3] = [DevStatus::None, DevStatus::ReadyForDev, DevStatus::Completed];
    pub fn is_none(&self) -> bool {
        *self == DevStatus::None
    }
    pub fn id(self) -> &'static str {
        match self {
            DevStatus::None => "none",
            DevStatus::ReadyForDev => "readyForDev",
            DevStatus::Completed => "completed",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            DevStatus::None => "No status",
            DevStatus::ReadyForDev => "Ready for dev",
            DevStatus::Completed => "Completed",
        }
    }
}

/// A note for developers on a layer (a Dev Mode annotation): its text and the properties it pins,
/// which Dev Mode shows with their current values.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Pinned property ids ("width", "fill", "fontSize"…; `figcraft_engine::annotations` lists
    /// them). Unknown ids are kept and ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<String>,
    /// The id of its category ([`AnnotationCategory`]; `None`: uncategorised). An id the file
    /// doesn't define reads as uncategorised.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

/// A main component (or component set) linked to the code component it is built as, in one
/// language: Dev Mode shows the snippet its template makes instead of generated code
/// (`figcraft_engine::code_connect`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeLink {
    /// `react`, `leptos`, `vue`, `swiftui`, `compose`, `arkui`, `flutter` or `raw`.
    pub language: String,
    /// What the snippet imports from (`@acme/ui`, a Swift module, a Kotlin name).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub import_path: String,
    /// The code component's name.
    pub name: String,
    /// The snippet with `{property}` and `{property ? "a" : "b"}` placeholders.
    pub template: String,
    /// Where the code component lives, relative to the code repository.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// What a property's design values are called in code: property → design value → code value.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, BTreeMap<String, String>>,
    /// Notes for whoever uses the component.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

/// A dev resource: a link for developers attached to a layer. The URL is data only: it is shown
/// and opened when someone clicks it, never fetched.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevResource {
    pub url: String,
    pub name: String,
}

/// A measurement kept on the canvas for developers, stored on the layer it starts from: to another
/// layer (`to`), or across one of the layer's own sides (`side`). Dev Mode draws it from the layers'
/// current bounds, so it follows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measurement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<NodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<crate::Side>,
}

/// A kind of annotation (Development, Accessibility…): its stable id, name and the colour its
/// callouts are drawn in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnnotationCategory {
    pub id: String,
    pub name: String,
    pub color: Color,
}

impl AnnotationCategory {
    /// The colours offered for categories (the defaults take the first four).
    pub const COLORS: [Color; 8] = [
        Color::from_rgb8_const(0x2F, 0x6F, 0xEB),
        Color::from_rgb8_const(0x8A, 0x4F, 0xE0),
        Color::from_rgb8_const(0x1E, 0x9E, 0x6A),
        Color::from_rgb8_const(0xD9, 0x7A, 0x06),
        Color::from_rgb8_const(0xD6, 0x3A, 0x3A),
        Color::from_rgb8_const(0xD1, 0x3F, 0x9B),
        Color::from_rgb8_const(0x11, 0x92, 0xA8),
        Color::from_rgb8_const(0x6B, 0x72, 0x80),
    ];

    pub fn new(id: &str, name: &str, color: Color) -> Self {
        Self { id: id.to_string(), name: name.to_string(), color }
    }

    /// The categories a file starts with.
    pub fn defaults() -> Vec<AnnotationCategory> {
        let [dev, interaction, a11y, content, ..] = Self::COLORS;
        vec![
            Self::new("development", "Development", dev),
            Self::new("interaction", "Interaction", interaction),
            Self::new("accessibility", "Accessibility", a11y),
            Self::new("content", "Content", content),
        ]
    }
}

/// A ruler guide on a page or frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    /// `true` for a vertical guide (x position), `false` for horizontal (y).
    pub vertical: bool,
    pub offset: f64,
}

impl NodeKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            NodeKind::Page { .. } => "PAGE",
            NodeKind::Frame => "FRAME",
            NodeKind::Group => "GROUP",
            NodeKind::Section { .. } => "SECTION",
            NodeKind::Rectangle => "RECTANGLE",
            NodeKind::Ellipse { .. } => "ELLIPSE",
            NodeKind::Polygon { .. } => "POLYGON",
            NodeKind::Star { .. } => "STAR",
            NodeKind::Line => "LINE",
            NodeKind::Vector { .. } => "VECTOR",
            NodeKind::Text(_) => "TEXT",
            NodeKind::BooleanOp { .. } => "BOOLEAN_OPERATION",
            NodeKind::Component { .. } => "COMPONENT",
            NodeKind::ComponentSet { .. } => "COMPONENT_SET",
            NodeKind::Instance { .. } => "INSTANCE",
            NodeKind::Slice => "SLICE",
        }
    }

    /// The label the design panel's type dropdown shows.
    pub fn label(&self) -> &'static str {
        match self {
            NodeKind::Page { .. } => "Page",
            NodeKind::Frame => "Frame",
            NodeKind::Group => "Group",
            NodeKind::Section { .. } => "Section",
            NodeKind::Rectangle => "Rectangle",
            NodeKind::Ellipse { .. } => "Ellipse",
            NodeKind::Polygon { .. } => "Polygon",
            NodeKind::Star { .. } => "Star",
            NodeKind::Line => "Line",
            NodeKind::Vector { .. } => "Vector",
            NodeKind::Text(_) => "Text",
            NodeKind::BooleanOp { op } => op.label(),
            NodeKind::Component { .. } => "Component",
            NodeKind::ComponentSet { .. } => "Component set",
            NodeKind::Instance { .. } => "Instance",
            NodeKind::Slice => "Slice",
        }
    }

    /// Frame-like nodes: can have auto layout, clip content, layout grids, and act as artboards.
    pub fn is_frame_like(&self) -> bool {
        matches!(self, NodeKind::Frame | NodeKind::Component { .. } | NodeKind::ComponentSet { .. } | NodeKind::Instance { .. })
    }

    /// Nodes that may contain children.
    pub fn is_container(&self) -> bool {
        matches!(
            self,
            NodeKind::Page { .. }
                | NodeKind::Frame
                | NodeKind::Group
                | NodeKind::Section { .. }
                | NodeKind::BooleanOp { .. }
                | NodeKind::Component { .. }
                | NodeKind::ComponentSet { .. }
                | NodeKind::Instance { .. }
        )
    }

    /// Group-like containers whose bounds follow their children.
    pub fn bounds_follow_children(&self) -> bool {
        matches!(self, NodeKind::Group | NodeKind::BooleanOp { .. })
    }

    /// Shapes with a geometric outline of their own.
    pub fn is_shape(&self) -> bool {
        matches!(
            self,
            NodeKind::Rectangle
                | NodeKind::Ellipse { .. }
                | NodeKind::Polygon { .. }
                | NodeKind::Star { .. }
                | NodeKind::Line
                | NodeKind::Vector { .. }
        )
    }

    /// Kinds whose corners can be rounded from the panel. A boolean group has one radius for every
    /// sharp corner of its result.
    pub fn has_corner_radius(&self) -> bool {
        matches!(
            self,
            NodeKind::Rectangle
                | NodeKind::Frame
                | NodeKind::Component { .. }
                | NodeKind::ComponentSet { .. }
                | NodeKind::Instance { .. }
                | NodeKind::Polygon { .. }
                | NodeKind::Star { .. }
                | NodeKind::Vector { .. }
                | NodeKind::Section { .. }
                | NodeKind::BooleanOp { .. }
        )
    }

    /// Kinds with a radius per corner (the others, boolean groups included, round every corner alike).
    pub fn has_independent_corners(&self) -> bool {
        self.has_corner_radius()
            && !matches!(self, NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Vector { .. } | NodeKind::BooleanOp { .. })
    }

    /// Kinds whose rounded corners are drawn with corner smoothing: a vector only when its network
    /// has a closed region (an open path's rounded points are drawn without it). A boolean group's
    /// smoothing applies to its result's corners between straight edges.
    pub fn has_corner_smoothing(&self) -> bool {
        match self {
            NodeKind::Vector { network } => !network.regions.is_empty(),
            _ => self.has_corner_radius(),
        }
    }

    pub fn text(&self) -> Option<&TextData> {
        match self {
            NodeKind::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut TextData> {
        match self {
            NodeKind::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// A layer's generation token: assigned when the layer is made and again when it is copied, and
/// never changed while the layer lives, so undoing a deletion restores the same token with the
/// same layer. [`NodeId`]s are rewound by undo snapshots and so are reused by the next layer made
/// after an undo (#3604); a plugin holding an old id can then mistake the new layer for the one it
/// meant. Comparing ids together with this token tells the two layers apart.
///
/// Serialized as a 32-digit hex string in text formats (a JSON number would lose bits past 2^53
/// in plugin hosts) and as a bare `u128` in binary ones. `ZERO` is "no token": layers from files
/// saved before tokens existed read as `ZERO`, are left out of the file again, and readers treat
/// them by id alone until the layer is copied or remade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeGuid(pub u128);

impl NodeGuid {
    /// No token (a layer from a file saved before tokens existed).
    pub const ZERO: NodeGuid = NodeGuid(0);

    /// Whether this is [`ZERO`](Self::ZERO): no token, only the id identifies the layer.
    pub fn is_zero(&self) -> bool {
        self.0 == 0
    }

    /// A token no earlier call in this process returned. The counter lives outside the document,
    /// so restoring an undo snapshot (which rewinds the document's own id counter) cannot rewind
    /// it. The seed is per-runtime entropy (see `seed_material`), so another process's (or tab's)
    /// sequence does not line up with this one's either.
    pub fn fresh() -> NodeGuid {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        static SEED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let seed = *SEED.get_or_init(seed_material);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Both halves are bijections of `n` for a fixed seed, so distinct counters never collide.
        let lo = mix64(n ^ seed);
        let hi = mix64(n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed.rotate_left(32));
        let v = ((u128::from(hi)) << 64) | u128::from(lo);
        NodeGuid(if v == 0 { 1 } else { v })
    }
}

/// This runtime's seed for [`NodeGuid::fresh`]: its random bytes (where it has any) mixed with
/// its clock. Two runtimes must not share a seed — on the web every tab would otherwise mint the
/// same tokens in the same order, and saved-and-synced files would carry the duplicates.
pub(crate) fn seed_material() -> u64 {
    mix_seed(random_bytes(), clock_bits())
}

/// Mix a runtime's random bytes (when it has any) with its clock reading into a seed. Pure, so
/// the mixing is testable on every platform; which inputs a platform supplies is `random_bytes`
/// and `clock_bits` below.
pub(crate) fn mix_seed(random: Option<[u8; 8]>, clock: u64) -> u64 {
    let random = random.map_or(0x9E37_79B9_7F4A_7C15, u64::from_le_bytes);
    mix64(clock ^ random.rotate_left(32) ^ 0xD1B5_4A32_D192_ED03)
}

/// Eight bytes from the platform's random source, where it has one: the browser's
/// `crypto.getRandomValues` on wasm (eight bytes make two tabs' token sequences unrelated, where
/// a clock alone could still collide within the same millisecond). Native builds have none here
/// and rely on the clock below (system time and pid), which no other process shares either.
#[cfg(target_arch = "wasm32")]
fn random_bytes() -> Option<[u8; 8]> {
    let window = web_sys::window()?;
    let crypto = window.crypto().ok()?;
    let mut bytes = [0u8; 8];
    crypto.get_random_values_with_u8_array(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn random_bytes() -> Option<[u8; 8]> {
    None
}

/// The runtime clock as seed bits: system time (and pid) natively; the browser's `Date.now`
/// mixed with the standard library's per-process hash keys on wasm — the fallback when `crypto`
/// is unavailable (a non-secure context), and still per-runtime through the load-time clock.
#[cfg(not(target_arch = "wasm32"))]
fn clock_bits() -> u64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    now ^ u64::from(std::process::id()).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

#[cfg(target_arch = "wasm32")]
fn clock_bits() -> u64 {
    use std::hash::BuildHasher as _;
    let keys = std::collections::hash_map::RandomState::new().hash_one(0u8);
    js_sys::Date::now().to_bits() ^ keys
}

/// SplitMix64's finalizer: a bijection on `u64` that avalanches the counter's bits.
fn mix64(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl std::fmt::Display for NodeGuid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

impl Serialize for NodeGuid {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if serializer.is_human_readable() { serializer.serialize_str(&self.to_string()) } else { serializer.serialize_u128(self.0) }
    }
}

impl<'de> Deserialize<'de> for NodeGuid {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Hex;
        impl serde::de::Visitor<'_> for Hex {
            type Value = NodeGuid;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a guid as 32 hex digits (or an empty string for none)")
            }

            fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<NodeGuid, E> {
                let hex: String = s.chars().filter(|c| *c != '-').collect();
                if hex.is_empty() {
                    return Ok(NodeGuid::ZERO);
                }
                u128::from_str_radix(hex.trim(), 16).map(NodeGuid).map_err(serde::de::Error::custom)
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<NodeGuid, E> {
                Ok(NodeGuid(u128::from(v)))
            }

            fn visit_u128<E: serde::de::Error>(self, v: u128) -> Result<NodeGuid, E> {
                Ok(NodeGuid(v))
            }
        }
        if deserializer.is_human_readable() { deserializer.deserialize_any(Hex) } else { deserializer.deserialize_u128(Hex) }
    }
}

/// One node of the scene graph.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    /// Generation token (see [`NodeGuid`]): fresh for every layer made or copied, kept by undo.
    #[serde(default, skip_serializing_if = "NodeGuid::is_zero")]
    pub guid: NodeGuid,
    pub name: String,
    #[serde(flatten)]
    pub kind: NodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<NodeId>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub children: Vec<NodeId>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub locked: bool,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f32,
    #[serde(default = "pass", skip_serializing_if = "is_pass")]
    pub blend: BlendMode,
    /// Transform relative to the parent (the page for top-level nodes).
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    pub transform: Affine,
    pub width: f64,
    pub height: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub fills: Vec<Paint>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub strokes: Vec<Paint>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub stroke: StrokeProps,
    #[serde(default, skip_serializing_if = "is_default")]
    pub effects: Vec<Effect>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub corners: Corners,
    #[serde(default, skip_serializing_if = "is_default")]
    pub constraints: Constraints,
    /// Auto layout (frame-like nodes only).
    #[serde(default, skip_serializing_if = "is_default")]
    pub layout: Option<AutoLayout>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub child_layout: ChildLayout,
    /// Clip content (frames).
    #[serde(default, skip_serializing_if = "is_default")]
    pub clip: bool,
    /// This node masks the siblings above it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub is_mask: bool,
    /// How a mask masks: by its alpha, its outline, or its luminance.
    #[serde(default, skip_serializing_if = "MaskType::is_alpha")]
    pub mask_type: MaskType,
    /// A mask that also draws as a layer, under what it masks, instead of only masking.
    #[serde(default, skip_serializing_if = "is_default")]
    pub show_mask: bool,
    /// A group's repeat: its layers drawn again around a circle or along a line ([`crate::Repeat`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeat: Option<Box<crate::Repeat>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub grids: Vec<LayoutGrid>,
    /// A page's or frame's ruler guides, in its own coordinates (see [`guides_key`]).
    #[serde(flatten, with = "guides_key")]
    pub guides: Vec<Guide>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub exports: Vec<ExportSetting>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interactions: Vec<Interaction>,
    /// Motion (keyframe) animation: property tracks and clips. Empty for most nodes.
    #[serde(default, skip_serializing_if = "NodeMotion::is_empty")]
    pub motion: NodeMotion,
    #[serde(default, skip_serializing_if = "is_default")]
    pub overflow: Overflow,
    #[serde(default, skip_serializing_if = "is_default")]
    pub scroll_position: ScrollPosition,
    #[serde(default, skip_serializing_if = "is_default")]
    pub styles: StyleRefs,
    /// Variable bindings: field name ("fills/0/color", "width", "cornerRadius", "characters", …) → id.
    #[serde(default, skip_serializing_if = "is_default")]
    pub bound: BTreeMap<String, VariableId>,
    /// Explicit variable modes (collection → mode) set on this container.
    #[serde(default, skip_serializing_if = "is_default")]
    pub var_modes: BTreeMap<CollectionId, ModeId>,
    /// An instance's scale factor (the Scale tool): the variables bound on its layers draw at their
    /// value times this, and times the factors of the instances around it. 1 on everything else.
    #[serde(default = "one64", skip_serializing_if = "is_one64")]
    pub scale_factor: f64,
    /// In a boolean group: how this operand combines with the operands below it (`None`: the
    /// group's operation). Ignored for the bottom operand and outside boolean groups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bool_op: Option<BoolOp>,
    /// Lock aspect ratio when resizing from the panel.
    #[serde(default, skip_serializing_if = "is_default")]
    pub constrain_proportions: bool,
    /// Inside an instance: the node of the main component this one mirrors.
    #[serde(default, skip_serializing_if = "is_default")]
    pub source: Option<NodeId>,
    /// A nested instance inside a main component whose properties show on the main's instances.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exposed: bool,

    /// Handoff status of a frame or section (shown as a badge next to its name).
    #[serde(default, skip_serializing_if = "DevStatus::is_none")]
    pub dev_status: DevStatus,
    /// Ready for dev or completed, but its contents changed since it was marked (shown as changed
    /// until the change is resolved or the layer is marked again).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dev_changed: bool,
    /// Why the last change to a ready-for-dev layer was made (entered when resolving it).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dev_note: String,
    /// Inside an instance: property groups overridden locally ("fills", "characters", …; "slot":
    /// this slot holds the instance's own content).
    #[serde(default, skip_serializing_if = "is_default")]
    pub overrides: BTreeSet<String>,
    /// Component property references: which property controls this node's
    /// "visible" (boolean), "characters" (text) or "mainComponent" (instance swap), or which slot
    /// property this frame is ("slot").
    #[serde(default, skip_serializing_if = "is_default")]
    pub prop_refs: BTreeMap<String, String>,
    /// Free-form plugin / agent data.
    #[serde(default, skip_serializing_if = "is_default")]
    pub plugin_data: BTreeMap<String, String>,
    /// Dev Mode annotations, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<Annotation>,
    /// Main components and component sets: the code components they are linked to, one per
    /// language.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_links: Vec<CodeLink>,
    /// Main components and component sets: a link to their documentation (an http or https URL),
    /// read through [`Node::docs_url`]. Shared, so the field costs a layer without one a pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs_url: Option<Shared<String>>,
    /// Dev resources: links for developers (docs, code, tickets…), in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dev_resources: Vec<DevResource>,
    /// Dev Mode measurements that start from this layer, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measurements: Vec<Measurement>,
    /// On a board: what this object is (a sticky note, a connector, a stamp…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<crate::BoardItem>,
    /// A document (a frame): its Markdown source, which its layers are built from
    /// ([`crate::md_blocks`]). Shared so undo snapshots don't copy a long source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markdown: Option<Shared<String>>,
}

pub(crate) fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.0
}
fn one64() -> f64 {
    1.0
}
fn pass() -> BlendMode {
    BlendMode::PassThrough
}
fn identity() -> Affine {
    Affine::IDENTITY
}

// Fields at their default value are left out of the JSON (the file is several times smaller and
// faster to write and read); reading fills them back in from the same defaults.

/// Whether `v` is its type's default (what `#[serde(default)]` reads back for a missing field).
pub(crate) fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}
fn is_yes(v: &bool) -> bool {
    *v == yes()
}
fn is_one64(v: &f64) -> bool {
    *v == 1.0
}
fn is_one(v: &f32) -> bool {
    *v == one()
}
fn is_pass(v: &BlendMode) -> bool {
    *v == pass()
}
fn is_identity(v: &Affine) -> bool {
    *v == identity()
}

/// A layer's `guides` key: left out when there are none, and every `guides` list the layer has is
/// read. Pages used to keep their guides in [`NodeKind::Page`] while the layer field took the
/// `guides` key on reading, so a reopened page lost its guides, and saving it then wrote two
/// `guides` keys, which a plain field refuses (#1476). Both lists are kept, in file order.
mod guides_key {
    use super::Guide;
    use serde::de::{IgnoredAny, MapAccess, Visitor};
    use serde::ser::SerializeMap;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::fmt;

    const KEY: &str = "guides";

    /// Write `guides` as the layer's `guides` key, or nothing when there are none.
    pub fn serialize<S: Serializer>(guides: &[Guide], s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        if !guides.is_empty() {
            map.serialize_entry(KEY, guides)?;
        }
        map.end()
    }

    /// Read every `guides` list among the layer's fields, joined in file order.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Guide>, D::Error> {
        d.deserialize_map(Lists)
    }

    /// Reads the `guides` lists of a layer's fields and skips the other fields.
    struct Lists;

    impl<'de> Visitor<'de> for Lists {
        type Value = Vec<Guide>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a layer's fields")
        }
        /// Every `guides` value joined, in order; a malformed one is an error.
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Vec<Guide>, A::Error> {
            let mut guides = Vec::new();
            while let Some(key) = map.next_key::<Key>()? {
                if key.0 {
                    guides.extend(map.next_value::<Vec<Guide>>()?);
                } else {
                    map.next_value::<IgnoredAny>()?;
                }
            }
            Ok(guides)
        }
    }

    /// Whether a field name is `guides` (without copying the name).
    struct Key(bool);

    impl<'de> Deserialize<'de> for Key {
        /// Compare a field name with `guides` as it is read.
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            struct Name;
            impl Visitor<'_> for Name {
                type Value = Key;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a field name")
                }
                /// `guides` or another field.
                fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Key, E> {
                    Ok(Key(s == KEY))
                }
            }
            d.deserialize_identifier(Name)
        }
    }
}

/// The plugin-data keys that tie a main to the file it was pasted from (`fig.guid`, `fig.key`,
/// `fig.file`); `fig.main` (an instance's pointer at its main) is not among them.
pub const FIGMA_IDENTITY_KEYS: [&str; 3] = ["fig.guid", "fig.key", "fig.file"];

/// The plugin-data key marking a layer whose name was given by hand (a rename): FigCraft's own
/// bookkeeping, so renaming layers from their content keeps that name.
pub const NAMED_BY_HAND_KEY: &str = "figcraft.named";

/// The plugin-data key a REST import leaves on a frame standing in for an instance of a library
/// component the file doesn't hold: that component's library key (`fig.key` on the main). An
/// enabled library publishing a component with that key can turn the frame into its instance.
pub const FIGMA_MAIN_KEY: &str = "fig.mainKey";

/// Next to [`FIGMA_MAIN_KEY`]: the instance's text and boolean property values, a JSON object by
/// property name.
pub const FIGMA_MAIN_PROPS: &str = "fig.mainProps";

/// The REST id of a layer within its keyed component. On an instance copy only the main
/// layer's part is kept. This is a relative match for relinking, never a global paste identity.
pub const FIGMA_LIBRARY_LAYER: &str = "fig.libraryLayer";

impl Node {
    /// The paints a vector's regions or a text's style and runs draw with besides the layer's own
    /// fills.
    pub fn own_paints(&self) -> impl Iterator<Item = &Paint> {
        let regions = match &self.kind {
            NodeKind::Vector { network } => network.regions.as_slice(),
            _ => &[],
        };
        let text = match &self.kind {
            NodeKind::Text(t) => Some(t),
            _ => None,
        };
        let styles = text.into_iter().flat_map(|t| std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)));
        regions.iter().filter_map(|r| r.fills.as_deref()).chain(styles.filter_map(|s| s.fills.as_deref())).flatten()
    }

    /// Every paint the layer draws with: its fills and strokes, its vector regions' own fills and
    /// its text runs' own fills.
    pub fn paints(&self) -> impl Iterator<Item = &Paint> {
        self.fills.iter().chain(&self.strokes).chain(self.own_paints())
    }

    /// This main component's or set's documentation link (empty when it has none).
    pub fn docs_url(&self) -> &str {
        self.docs_url.as_deref().map_or("", String::as_str)
    }

    /// Drop the Figma identity of a pasted main from this layer: a copy FigCraft makes is not that
    /// main, and a second layer holding the identity would take later pastes. Keeps `fig.main`.
    pub fn drop_figma_identity(&mut self) {
        if self.plugin_data.contains_key("fig.main")
            && let Some(file) = self.plugin_data.remove("fig.file")
        {
            self.plugin_data.entry("fig.mainFile".into()).or_insert(file);
        }
        for k in FIGMA_IDENTITY_KEYS {
            self.plugin_data.remove(k);
        }
    }

    /// Whether this layer carries a Figma identity (see [`Node::drop_figma_identity`]).
    pub fn has_figma_identity(&self) -> bool {
        FIGMA_IDENTITY_KEYS.iter().any(|k| self.plugin_data.contains_key(*k))
    }

    /// A node with Figma's defaults for its kind.
    pub fn new(id: NodeId, kind: NodeKind, name: impl Into<String>, width: f64, height: f64) -> Self {
        let fills = match &kind {
            NodeKind::Frame | NodeKind::Component { .. } => vec![Paint::solid(Color::WHITE)],
            NodeKind::Section { .. } => vec![Paint::solid(Color::WHITE)],
            NodeKind::Rectangle | NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Vector { .. } => {
                vec![Paint::solid(Color::DEFAULT_SHAPE)]
            }
            NodeKind::Text(_) => vec![Paint::solid(Color::BLACK)],
            _ => vec![],
        };
        let strokes = match &kind {
            NodeKind::Line => vec![Paint::solid(Color::BLACK)],
            NodeKind::ComponentSet { .. } => vec![Paint::solid(Color::from_rgb8_const(0x97, 0x47, 0xFF))],
            _ => vec![],
        };
        let stroke = match &kind {
            NodeKind::Line | NodeKind::Vector { .. } => StrokeProps { align: StrokeAlign::Center, ..Default::default() },
            NodeKind::ComponentSet { .. } => StrokeProps { dashes: vec![10.0, 5.0], ..Default::default() },
            _ => StrokeProps::default(),
        };
        // Every layer starts pass-through, shapes and text too, so a paint's own blend mode reaches
        // the layers under it; Normal makes a layer blend its paints among themselves first.
        let blend = BlendMode::PassThrough;
        let clip = matches!(kind, NodeKind::Frame | NodeKind::Component { .. } | NodeKind::ComponentSet { .. } | NodeKind::Instance { .. });
        let corners = match &kind {
            NodeKind::ComponentSet { .. } => Corners { radii: [5.0; 4], ..Corners::default() },
            _ => Corners::default(),
        };
        Self {
            id,
            guid: NodeGuid::fresh(),
            name: name.into(),
            kind,
            parent: None,
            children: Vec::new(),
            visible: true,
            locked: false,
            opacity: 1.0,
            blend,
            transform: Affine::IDENTITY,
            width: width.max(0.0),
            height: height.max(0.0),
            fills,
            strokes,
            stroke,
            effects: Vec::new(),
            corners,
            constraints: Constraints::default(),
            layout: None,
            child_layout: ChildLayout::default(),
            clip,
            is_mask: false,
            mask_type: MaskType::Alpha,
            show_mask: false,
            repeat: None,
            grids: Vec::new(),
            guides: Vec::new(),
            exports: Vec::new(),
            interactions: Vec::new(),
            motion: NodeMotion::default(),
            overflow: Default::default(),
            scroll_position: Default::default(),
            styles: StyleRefs::default(),
            bound: BTreeMap::new(),
            var_modes: BTreeMap::new(),
            scale_factor: 1.0,
            bool_op: None,
            constrain_proportions: false,
            source: None,
            exposed: false,

            dev_status: DevStatus::None,
            dev_changed: false,
            dev_note: String::new(),
            overrides: BTreeSet::new(),
            prop_refs: BTreeMap::new(),
            plugin_data: BTreeMap::new(),
            annotations: Vec::new(),
            code_links: Vec::new(),
            docs_url: None,
            dev_resources: Vec::new(),
            measurements: Vec::new(),
            board: None,
            markdown: None,
        }
    }

    /// A new section with the look sections are created with (white, a light grey border, slightly
    /// rounded, contents unclipped).
    pub fn new_section(id: NodeId, name: impl Into<String>, width: f64, height: f64) -> Self {
        let mut n = Self::new(id, NodeKind::Section { contents_hidden: false }, name, width, height);
        n.strokes = vec![Paint::solid(crate::section_tone::SECTION_BORDER.0)];
        n.corners.radii = [2.0; 4];
        n.clip = false;
        n
    }

    pub fn size(&self) -> (f64, f64) {
        (self.width, self.height)
    }

    pub fn local_rect(&self) -> figcraft_geom::Rect {
        figcraft_geom::Rect::new(0.0, 0.0, self.width, self.height)
    }

    /// The box the layer takes under `xf`, as its group fits it: tight around a whole ellipse
    /// (the box of its turned rect would be much wider), the box of its rect for arcs and every
    /// other kind.
    pub fn fit_box(&self, xf: Affine) -> figcraft_geom::Rect {
        match &self.kind {
            NodeKind::Ellipse { sweep, .. } if figcraft_geom::full_sweep(*sweep) => figcraft_geom::transform_ellipse_bbox(xf, self.local_rect()),
            _ => figcraft_geom::transform_rect_bbox(xf, self.local_rect()),
        }
    }

    pub fn is_page(&self) -> bool {
        matches!(self.kind, NodeKind::Page { .. })
    }

    /// A layer selected and moved as a whole that takes no other layers in: a board object (a
    /// sticky, a shape with text, a stamp…) or a document, whose layers its source makes.
    pub fn is_board_atom(&self) -> bool {
        self.board.as_ref().is_some_and(crate::BoardItem::is_atom) || self.markdown.is_some()
    }

    /// The regions of a vector whose own fills follow a shared style or variables (none for other
    /// layers), with their index.
    pub fn linked_regions(&self) -> impl Iterator<Item = (usize, &crate::vector::Region)> {
        let regions = match &self.kind {
            NodeKind::Vector { network } => network.regions.as_slice(),
            _ => &[],
        };
        regions.iter().enumerate().filter(|(_, r)| r.is_linked())
    }

    /// Every variable the layer binds: its own bindings, then those of its vector regions' paints,
    /// then those of its interactions' timing.
    pub fn bound_variables(&self) -> impl Iterator<Item = &VariableId> {
        self.bound
            .values()
            .chain(self.linked_regions().flat_map(|(_, r)| r.bound.values()))
            .chain(self.interactions.iter().flat_map(|it| it.bound.values()))
    }

    /// Re-point the variables its interactions' timing is bound to through `var` (`None` drops the
    /// binding; the field keeps the value it shows).
    pub fn map_interaction_variables(&mut self, mut var: impl FnMut(&str) -> Option<VariableId>) {
        for it in self.interactions.iter_mut().filter(|it| !it.bound.is_empty()) {
            it.bound = std::mem::take(&mut it.bound).into_iter().filter_map(|(f, v)| Some((f, var(&v)?))).collect();
        }
    }

    /// Re-point what the regions of a vector follow: each style link through `style` and each
    /// bound variable through `var` (`None` drops the link or binding). Only a vector with such
    /// regions is touched, so other layers keep sharing their network.
    pub fn map_region_links(&mut self, mut style: impl FnMut(&str) -> Option<StyleId>, mut var: impl FnMut(&str) -> Option<VariableId>) {
        if self.linked_regions().next().is_none() {
            return;
        }
        let NodeKind::Vector { network } = &mut self.kind else { return };
        for r in network.regions.iter_mut().filter(|r| r.is_linked()) {
            r.fill_style = r.fill_style.take().and_then(|s| style(&s));
            r.bound = std::mem::take(&mut r.bound).into_iter().filter_map(|(f, v)| Some((f, var(&v)?))).collect();
        }
    }

    /// Whether this layer puts nothing on the canvas: no visible fill (its own, a vector
    /// region's or a text run's), stroke or effect and no children (a placeholder box whose image was taken out,
    /// an empty frame).
    pub fn draws_nothing(&self) -> bool {
        self.children.is_empty() && self.paints_nothing()
    }

    /// [`draws_nothing`](Self::draws_nothing), its children aside: an unpainted frame.
    pub fn paints_nothing(&self) -> bool {
        let shows = |f: &Option<Vec<Paint>>| f.as_deref().is_some_and(|f| f.iter().any(|p| p.visible));
        let region_fill = match &self.kind {
            NodeKind::Vector { network } => network.regions.iter().any(|r| shows(&r.fills)),
            NodeKind::Text(t) => shows(&t.style.fills) || t.runs.iter().any(|r| shows(&r.style.fills)),
            _ => false,
        };
        !self.fills.iter().any(|f| f.visible) && !region_fill && !self.has_visible_stroke() && !self.effects.iter().any(crate::Effect::shows)
    }

    /// Why each of the layer's code shaders that can't be drawn draws nothing, naming the layer.
    pub fn shader_problems(&self) -> impl Iterator<Item = String> + '_ {
        self.effects.iter().filter_map(|e| e.code_problem().map(|p| format!("{} “{}”: {p}", self.id, self.name)))
    }

    /// A section whose contents are hidden: only its name and outline show; its children are
    /// skipped when rendering and hit testing.
    pub fn hides_contents(&self) -> bool {
        matches!(self.kind, NodeKind::Section { contents_hidden: true })
    }

    /// Marked ready for dev or completed, and its contents changed since it was marked.
    pub fn has_dev_change(&self) -> bool {
        !self.dev_status.is_none() && self.dev_changed
    }

    /// Whether `self` and `other` differ only in handoff status and whether a section's contents
    /// are hidden (neither counts as a change to the design).
    pub fn same_design(&self, other: &Node) -> bool {
        if self == other {
            return true;
        }
        let plain = |n: &Node| {
            let mut n = n.clone();
            n.dev_status = DevStatus::None;
            n.dev_changed = false;
            n.dev_note.clear();
            if let NodeKind::Section { contents_hidden } = &mut n.kind {
                *contents_hidden = false;
            }
            n
        };
        plain(self) == plain(other)
    }

    /// The ruler guides on this page or frame, in its own coordinates.
    pub fn guides(&self) -> &[Guide] {
        &self.guides
    }

    /// The ruler guides on this page or frame, to edit.
    pub fn guides_mut(&mut self) -> &mut Vec<Guide> {
        &mut self.guides
    }

    /// Children in paint order, bottom to top: the child list, reversed in an auto layout frame
    /// whose first child paints on top (canvas stacking; the layer order stays as it is).
    pub fn paint_order(&self) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        let rev = self.layout.as_ref().is_some_and(|l| l.reverse_z);
        let n = self.children.len();
        (0..n).filter_map(move |i| self.children.get(if rev { n - 1 - i } else { i }).copied())
    }

    /// Whether this group or frame blends its children among themselves before the result meets
    /// what is behind it: set to Normal rather than pass-through (with children to blend).
    pub fn isolates_children(&self) -> bool {
        self.blend == BlendMode::Normal && self.kind.is_container() && !matches!(self.kind, NodeKind::BooleanOp { .. }) && !self.children.is_empty()
    }

    /// Whether an edge inheriting the layer's stroke colour can contribute ink.
    /// A solid's alpha may live in the paint opacity or in the colour itself.
    pub fn has_inherited_stroke_paint(&self) -> bool {
        use figcraft_color::PaintKind;
        self.strokes.iter().any(|p| {
            p.visible
                && p.opacity > 0.0
                && match &p.kind {
                    PaintKind::Solid { color } => color.a > 0.0,
                    PaintKind::Gradient(g) => g.stops.is_empty() || g.stops.iter().any(|s| s.color.a > 0.0),
                    PaintKind::Image(_) | PaintKind::Pattern(_) => true,
                }
        })
    }

    /// Whether painted strokes are present.
    pub fn has_visible_stroke(&self) -> bool {
        if let NodeKind::Vector { network } = &self.kind
            && network.has_segment_strokes()
        {
            let painted = self.has_inherited_stroke_paint();
            return network.segments.iter().any(|segment| {
                let edge = segment.stroke.unwrap_or_default();
                edge.color.map_or(painted, |c| c.a > 0.0) && edge.weight.unwrap_or(self.stroke.weight) > 0.0
            });
        }
        if !self.strokes.iter().any(|p| p.visible) {
            return false;
        }
        if self.stroke.weight > 0.0 {
            return true;
        }
        // Per-side weights (#3572): box-like kinds paint them at any overall weight; the other
        // kinds draw no per-side strokes, so their weight of 0 stays invisible.
        self.kind.has_independent_corners() && self.stroke.sides.is_some_and(|sides| sides.iter().any(|&w| w > 0.0))
    }

    /// A frame that doesn't clip its content paints its strokes under its children, so a child
    /// can cover its border (#2931); a clipping frame strokes over them.
    pub fn strokes_under_children(&self) -> bool {
        !self.clip && self.kind.is_frame_like()
    }

    /// Maximum distance painting can reach outside the node box: strokes and glyphs (local units)
    /// and effects (page units, see [`Node::effect_paint_reach`]), the same when the node's
    /// transform doesn't scale.
    pub fn paint_reach(&self) -> f64 {
        self.outline_reach() + self.effect_paint_reach()
    }

    /// How far (page units: effects are drawn at the same size however a layer is scaled) this
    /// node's effects paint outside its box, drop shadows' spread at sharp corners included.
    pub fn effect_paint_reach(&self) -> f64 {
        self.effects_reach() + effect_reach(self.spread_miter_reach())
    }

    /// Each visible drop shadow with a spread, as (local units, page units): a filled outline is
    /// grown by the spread (sharp corners' mitre included) before it is transformed, so that part
    /// follows the node's scale, and the shadow then reaches as far again as its offset and blur,
    /// from the layer its layer effects moved. Layers that aren't one outline spread in page units
    /// instead, as counted in [`Node::effect_paint_reach`].
    pub fn outline_spreads(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let corners = if self.grows_by_exactly_its_spread() { 1.0 } else { SPREAD_MITER_LIMIT };
        let layer = self.layer_effects_reach();
        let outlined = self.may_spread_as_an_outline() && self.shadows_spread();
        self.effects.iter().filter(|e| e.visible).filter_map(move |e| match &e.kind {
            EffectKind::DropShadow(s) if outlined && s.spread.is_finite() && s.spread > 0.0 => {
                let page = s.reach(0.0);
                Some((effect_reach(s.spread) * corners, layer + effect_reach(page)))
            }
            _ => None,
        })
    }

    /// How far (page units) this node's effects paint past what they apply to: the layer effects
    /// together (see [`Node::layer_effects_reach`]), then the largest of the others.
    pub fn effects_reach(&self) -> f64 {
        let reach = |e: &Effect| match &e.kind {
            EffectKind::DropShadow(s) if e.visible => s.reach(self.shadow_spread(s)),
            _ => e.reach(),
        };
        let fx = self.effects.iter().filter(|e| !e.moves_the_layer()).map(|e| effect_reach(reach(e))).fold(0.0, f64::max);
        self.layer_effects_reach() + fx
    }

    /// How far the layer blurs and texture move the layer's pixels together: they apply one after
    /// another, each moving what the one before it moved. Blurs one after another spread as one
    /// blur whose radius squared is the sum of theirs (Gaussians add their variances); texture
    /// scatters by up to its radius, added on. Drop shadows are cast from what they leave.
    pub fn layer_effects_reach(&self) -> f64 {
        let moving = || self.effects.iter().filter(|e| e.moves_the_layer());
        let blurs: f64 = moving().filter(|e| matches!(e.kind, EffectKind::LayerBlur(_))).map(|e| effect_reach(e.reach()).powi(2)).sum();
        let texture: f64 = moving().filter(|e| matches!(e.kind, EffectKind::Texture(_))).map(|e| effect_reach(e.reach())).sum();
        effect_reach(blurs.sqrt()) + texture
    }

    /// The page-space area this node paints itself under `world` (its children aside): its box
    /// grown by its strokes and glyphs, then by its effects (see [`Node::grow_by_effects`]).
    pub fn own_paint_bounds(&self, world: Affine) -> figcraft_geom::Rect {
        self.own_bounds_with(world, SHADOW_BLUR_REACH)
    }

    /// [`Node::own_paint_bounds`] as an export frames it: drop shadows count as far as their blur
    /// radius (what the reference tool's exports and render bounds take in; the faint tail of the
    /// blur past it stays out).
    pub fn own_export_bounds(&self, world: Affine) -> figcraft_geom::Rect {
        self.own_bounds_with(world, 1.0)
    }

    /// [`Node::own_paint_bounds`] with drop shadows' blur reaching `blur` times their radius.
    fn own_bounds_with(&self, world: Affine, blur: f64) -> figcraft_geom::Rect {
        let o = self.outline_reach();
        let base = self.local_rect().inflate(o, o);
        let grown = self.grow_by_effects_with(figcraft_geom::transform_rect_bbox(world, base), blur);
        // A filled outline's spread grows in local units (see [`Node::outline_spreads`]): a box by
        // its spread all round, sharp corners' mitres anywhere within a circle of it.
        let [a, b, c, d, _, _] = world.as_coeffs();
        let (exact, layer, outlined) =
            (self.grows_by_exactly_its_spread(), self.layer_effects_reach(), self.may_spread_as_an_outline() && self.shadows_spread());
        self.effects.iter().filter(|e| e.visible).fold(grown, |r, e| match &e.kind {
            EffectKind::DropShadow(s) if outlined && s.spread.is_finite() && s.spread > 0.0 => {
                let spread = effect_reach(s.spread);
                let outline = if exact {
                    figcraft_geom::transform_rect_bbox(world, base.inflate(spread, spread))
                } else {
                    let m = spread * SPREAD_MITER_LIMIT;
                    figcraft_geom::transform_rect_bbox(world, base).inflate(m * a.hypot(c), m * b.hypot(d))
                };
                let (g, (dx, dy)) = (layer + s.radius.abs() * blur, s.offset);
                if g.is_finite() && dx.is_finite() && dy.is_finite() && outline.is_finite() {
                    r.union(outline.inflate(g, g) + figcraft_geom::kurbo::Vec2::new(dx, dy))
                } else {
                    r
                }
            }
            _ => r,
        })
    }

    /// Page-space area `b` grown by what this node's visible effects paint around it: blurs all
    /// round, drop shadows towards their offset (in page units, as the renderer draws them), so a
    /// shadow falling down adds room below and none above.
    /// Layer blurs and texture grow it by what they reach together, and drop shadows are cast from
    /// that (see [`Node::layer_effects_reach`]).
    pub fn grow_by_effects(&self, b: figcraft_geom::Rect) -> figcraft_geom::Rect {
        self.grow_by_effects_with(b, SHADOW_BLUR_REACH)
    }

    /// [`Node::grow_by_effects`] as an export frames it (see [`Node::own_export_bounds`]).
    pub fn grow_by_export_effects(&self, b: figcraft_geom::Rect) -> figcraft_geom::Rect {
        self.grow_by_effects_with(b, 1.0)
    }

    /// [`Node::grow_by_effects`] with drop shadows' blur reaching `blur` times their radius.
    fn grow_by_effects_with(&self, b: figcraft_geom::Rect, blur: f64) -> figcraft_geom::Rect {
        let miter = self.spread_miter_reach();
        let layer = self.layer_effects_reach();
        let moved = if layer > 0.0 { b.inflate(layer, layer) } else { b };
        self.effects.iter().filter(|e| e.visible).fold(moved, |r, e| match &e.kind {
            EffectKind::DropShadow(s) => {
                let g = s.radius.abs() * blur + self.shadow_spread(s).max(0.0) + miter;
                let (dx, dy) = s.offset;
                if g.is_finite() && dx.is_finite() && dy.is_finite() {
                    r.union(moved.inflate(g, g) + figcraft_geom::kurbo::Vec2::new(dx, dy))
                } else {
                    r
                }
            }
            _ => r,
        })
    }

    /// Maximum reach of a stroke band, including wider edges of a vector.
    pub(crate) fn widest_stroke(&self) -> f64 {
        let mut weight = self.stroke.sides.map_or(self.stroke.weight, |s| s.iter().copied().fold(0.0, f64::max));
        if let NodeKind::Vector { network } = &self.kind {
            weight = network.segments.iter().filter_map(|s| s.stroke?.weight).fold(weight, f64::max);
        }
        self.stroke.max_weight_at(weight)
    }

    /// How far (local units) strokes and glyphs reach outside the box.
    pub fn outline_reach(&self) -> f64 {
        let stroke = if self.has_visible_stroke() {
            // Side weights are stroked with the brush, profile and wobble too (all of them, once wobbled).
            let w = self.widest_stroke();
            let base = match self.stroke.align {
                StrokeAlign::Inside => 0.0,
                StrokeAlign::Center => w / 2.0,
                StrokeAlign::Outside => w,
            };
            // Arrowheads are sized by the weight, whatever a width profile does.
            let point_arrows =
                matches!(&self.kind, NodeKind::Vector { network } if network.vertices.iter().any(|v| v.cap.is_some_and(StrokeCap::is_arrow)));
            let caps =
                if self.stroke.cap_start.is_arrow() || self.stroke.cap_end.is_arrow() || point_arrows { w.max(self.stroke.weight) * 3.0 } else { w };
            // Right-angled or smooth outlines (boxes, whole ellipses) end their mitres on the grown
            // box; an arc's corners don't.
            let miter = if self.outline_mitres_end_on_its_box() { 1.0 } else { self.stroke.miter_limit.clamp(1.0, 4.0) };
            // A dash's square end stands out along the path as far as the band does across it:
            // its corners reach √2 times as far from the path, past the box round a curve.
            let square_dashes = !self.stroke.dashes.is_empty() && self.stroke.band_caps().contains(&StrokeCap::Square);
            let corners = if square_dashes { miter.max(std::f64::consts::SQRT_2) } else { miter };
            base.max(if matches!(self.kind, NodeKind::Line | NodeKind::Vector { .. }) { caps } else { 0.0 }) * corners
        } else {
            0.0
        };
        let glyphs = if let NodeKind::Text(t) = &self.kind { t.path_reach() + t.trim_reach() } else { 0.0 };
        stroke + glyphs
    }

    /// Whether this node's drop shadows grow (or shrink) by their spread. A frame that doesn't clip
    /// its content casts them as it is, whatever their spread, as the reference tool draws them
    /// (measured, #2777); clipping its content again brings the spread back.
    pub fn shadows_spread(&self) -> bool {
        !(self.kind.is_frame_like() && !self.clip)
    }

    /// The spread drop shadow `s` of this node is drawn with: its own, or none (see
    /// [`Node::shadows_spread`]).
    pub fn shadow_spread(&self, s: &Shadow) -> f64 {
        if self.shadows_spread() { s.spread } else { 0.0 }
    }

    /// A copy of this node whose drop shadows have no spread, when it ignores theirs (see
    /// [`Node::shadows_spread`]) and one has a spread; `None` when it draws them as they are.
    /// Boxed: renderers keep it on the stack of every layer they draw.
    pub fn without_ignored_spread(&self) -> Option<Box<Node>> {
        let spreads = |e: &Effect| matches!(&e.kind, EffectKind::DropShadow(s) if s.spread != 0.0);
        if self.shadows_spread() || !self.effects.iter().any(spreads) {
            return None;
        }
        let mut n = Box::new(self.clone());
        for e in &mut n.effects {
            if let EffectKind::DropShadow(s) = &mut e.kind {
                s.spread = 0.0;
            }
        }
        Some(n)
    }

    /// Whether a drop shadow's spread can grow this node's outline (see [`Node::outline_spreads`]):
    /// not a group's or stroked text's, which the renderer spreads as pixels, in page units. Others
    /// can still turn out to be drawn that way (children, images with alpha): counted both ways.
    fn may_spread_as_an_outline(&self) -> bool {
        !(matches!(self.kind, NodeKind::Group) || (matches!(self.kind, NodeKind::Text(_)) && self.has_visible_stroke()))
    }

    /// Whether this node's outline has no sharp corners (right-angled ones aside), so mitres along
    /// it end on its box grown by as much: a box or a whole ellipse. An arc (an ellipse that doesn't
    /// go all the way round) has corners where its ends meet its sides.
    fn outline_mitres_end_on_its_box(&self) -> bool {
        match self.kind {
            NodeKind::Rectangle | NodeKind::Section { .. } => true,
            NodeKind::Ellipse { sweep, .. } => figcraft_geom::full_sweep(sweep),
            _ => self.kind.is_frame_like(),
        }
    }

    /// Whether a spread grows this node by exactly the spread: its outline mitres end on its box
    /// (see [`Node::outline_mitres_end_on_its_box`]), and so does its stroke. A dashed stroke is
    /// cut into dashes with corners wherever they fall round the outline, and a width profile, a
    /// brush or a dynamic stroke can give the stroke corners of its own, which the spread mitres out.
    fn grows_by_exactly_its_spread(&self) -> bool {
        let s = &self.stroke;
        let cornered = self.has_visible_stroke() && (!s.dashes.is_empty() || s.profile().is_some() || s.brush.is_some() || s.dynamic.is_some());
        !cornered && self.outline_mitres_end_on_its_box()
    }

    /// How much further than its spread a drop shadow can reach at the outline's sharp corners:
    /// spread moves the edges out in parallel and they meet in a mitre (see
    /// [`SPREAD_MITER_LIMIT`]). Rectangles, frames and whole ellipses grow by exactly the spread,
    /// unless their stroke has corners (see [`Node::grows_by_exactly_its_spread`]).
    fn spread_miter_reach(&self) -> f64 {
        if self.grows_by_exactly_its_spread() || !self.shadows_spread() {
            return 0.0;
        }
        self.effects
            .iter()
            .filter(|e| e.visible)
            .filter_map(|e| match &e.kind {
                EffectKind::DropShadow(s) if s.spread.is_finite() => Some(s.spread.max(0.0) * (SPREAD_MITER_LIMIT - 1.0)),
                _ => None,
            })
            .fold(0.0, f64::max)
    }
}

/// The most one effect's reach counts for (document units) when reaches are added up: far past any
/// canvas, and a sum of any number of them (or of their squares) stays finite.
const MAX_EFFECT_REACH: f64 = 1e100;

/// How many times its radius a drop shadow's blur reaches past the shape when everything it paints
/// counts: three standard deviations of a blur whose deviation is half the radius.
const SHADOW_BLUR_REACH: f64 = 1.5;

/// An effect's reach made safe to add: finite, in 0..[`MAX_EFFECT_REACH`].
fn effect_reach(r: f64) -> f64 {
    if r.is_finite() { r.clamp(0.0, MAX_EFFECT_REACH) } else { 0.0 }
}
