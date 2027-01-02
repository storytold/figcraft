//! A layer in JSON: every field of [`Node`], [`NodeLook`] and [`NodeRare`] side by side, as files,
//! the clipboard and collaborators have always had them.

use crate::NodeId;
use crate::anim::motion::NodeMotion;
use crate::node::{
    Annotation, BoolOp, CodeLink, DevResource, DevStatus, Guide, MaskType, Measurement, Node, NodeGuid, NodeKind, NodeLook, NodeRare, is_default, yes,
};
use crate::props::{AutoLayout, ChildLayout, Constraints, Corners, Effect, ExportSetting, LayoutGrid, StrokeProps};
use crate::proto::{Interaction, Overflow, ScrollPosition};
use crate::shared::Shared;
use crate::styles::{CollectionId, ModeId, StyleRefs, VariableId};
use figcraft_color::{BlendMode, Paint};
use figcraft_geom::Affine;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

/// Declares the fields once, for reading ([`Flat`]) and, borrowed, for writing ([`NodeFields`]).
macro_rules! flat_node {
    ($( $(#[$attr:meta])* $field:ident: $ty:ty, )*) => {
        /// A layer as it is read.
        #[derive(Deserialize)]
        struct Flat {
            $( $(#[$attr])* $field: $ty, )*
        }

        /// Every field of a layer, whichever part of it holds the field ([`Node::fields`]).
        /// Destructured without `..`, it makes code that must handle each field fail to build when
        /// one is added.
        #[derive(Serialize)]
        pub struct NodeFields<'a> {
            $( $(#[$attr])* pub $field: &'a $ty, )*
        }
    };
}

flat_node! {
    id: NodeId,
    #[serde(default, skip_serializing_if = "NodeGuid::is_zero")]
    guid: NodeGuid,
    name: String,
    #[serde(flatten)]
    kind: NodeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<NodeId>,
    #[serde(default, skip_serializing_if = "omit")]
    children: Vec<NodeId>,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    visible: bool,
    #[serde(default, skip_serializing_if = "omit")]
    locked: bool,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    opacity: f32,
    #[serde(default = "pass", skip_serializing_if = "is_pass")]
    blend: BlendMode,
    #[serde(default = "identity", skip_serializing_if = "is_identity")]
    transform: Affine,
    width: f64,
    height: f64,
    #[serde(default, skip_serializing_if = "omit")]
    fills: Vec<Paint>,
    #[serde(default, skip_serializing_if = "omit")]
    strokes: Vec<Paint>,
    #[serde(default, skip_serializing_if = "omit")]
    stroke: StrokeProps,
    #[serde(default, skip_serializing_if = "omit")]
    effects: Vec<Effect>,
    #[serde(default, skip_serializing_if = "omit")]
    corners: Corners,
    #[serde(default, skip_serializing_if = "omit")]
    constraints: Constraints,
    #[serde(default, skip_serializing_if = "omit")]
    layout: Option<AutoLayout>,
    #[serde(default, skip_serializing_if = "omit")]
    child_layout: ChildLayout,
    #[serde(default, skip_serializing_if = "omit")]
    clip: bool,
    #[serde(default, skip_serializing_if = "omit")]
    is_mask: bool,
    #[serde(default, skip_serializing_if = "MaskType::is_alpha")]
    mask_type: MaskType,
    #[serde(default, skip_serializing_if = "omit")]
    show_mask: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeat: Option<Box<crate::Repeat>>,
    #[serde(default, skip_serializing_if = "omit")]
    grids: Vec<LayoutGrid>,
    #[serde(flatten, with = "guides_key")]
    guides: Vec<Guide>,
    #[serde(default, skip_serializing_if = "omit")]
    exports: Vec<ExportSetting>,
    #[serde(default, skip_serializing_if = "omit")]
    interactions: Vec<Interaction>,
    #[serde(default, skip_serializing_if = "NodeMotion::is_empty")]
    motion: NodeMotion,
    #[serde(default, skip_serializing_if = "omit")]
    overflow: Overflow,
    #[serde(default, skip_serializing_if = "omit")]
    scroll_position: ScrollPosition,
    #[serde(default, skip_serializing_if = "omit")]
    styles: StyleRefs,
    #[serde(default, skip_serializing_if = "omit")]
    bound: BTreeMap<String, VariableId>,
    #[serde(default, skip_serializing_if = "omit")]
    var_modes: BTreeMap<CollectionId, ModeId>,
    #[serde(default = "one64", skip_serializing_if = "is_one64")]
    scale_factor: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bool_op: Option<BoolOp>,
    #[serde(default, skip_serializing_if = "omit")]
    constrain_proportions: bool,
    #[serde(default, skip_serializing_if = "omit")]
    source: Option<NodeId>,
    #[serde(default, skip_serializing_if = "omit")]
    exposed: bool,
    #[serde(default, skip_serializing_if = "DevStatus::is_none")]
    dev_status: DevStatus,
    #[serde(default, skip_serializing_if = "omit")]
    dev_changed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    dev_note: String,
    #[serde(default, skip_serializing_if = "omit")]
    overrides: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "omit")]
    prop_refs: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "omit")]
    plugin_data: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    code_links: Vec<CodeLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    docs_url: Option<Shared<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dev_resources: Vec<DevResource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    measurements: Vec<Measurement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    board: Option<crate::BoardItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    markdown: Option<Shared<String>>,
}

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.fields().serialize(s)
    }
}

impl Node {
    /// Every field of the layer, side by side.
    pub fn fields(&self) -> NodeFields<'_> {
        let Node {
            id,
            guid,
            name,
            kind,
            parent,
            children,
            visible,
            locked,
            is_mask,
            opacity,
            blend,
            transform,
            width,
            height,
            source,
            overrides,
            markdown,
            look,
        } = self;
        let NodeLook { fills, strokes, stroke, effects, corners, constraints, layout, child_layout, clip, styles, bound, prop_refs, rare } = &**look;
        let NodeRare {
            mask_type,
            show_mask,
            repeat,
            grids,
            guides,
            exports,
            interactions,
            motion,
            overflow,
            scroll_position,
            var_modes,
            scale_factor,
            bool_op,
            constrain_proportions,
            exposed,
            dev_status,
            dev_changed,
            dev_note,
            plugin_data,
            annotations,
            code_links,
            docs_url,
            dev_resources,
            measurements,
            board,
        } = &**rare;
        NodeFields {
            id,
            guid,
            name,
            kind,
            parent,
            children,
            visible,
            locked,
            opacity,
            blend,
            transform,
            width,
            height,
            fills,
            strokes,
            stroke,
            effects,
            corners,
            constraints,
            layout,
            child_layout,
            clip,
            is_mask,
            mask_type,
            show_mask,
            repeat,
            grids,
            guides,
            exports,
            interactions,
            motion,
            overflow,
            scroll_position,
            styles,
            bound,
            var_modes,
            scale_factor,
            bool_op,
            constrain_proportions,
            source,
            exposed,
            dev_status,
            dev_changed,
            dev_note,
            overrides,
            prop_refs,
            plugin_data,
            annotations,
            code_links,
            docs_url,
            dev_resources,
            measurements,
            board,
            markdown,
        }
    }
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let Flat {
            id,
            guid,
            name,
            kind,
            parent,
            children,
            visible,
            locked,
            opacity,
            blend,
            transform,
            width,
            height,
            fills,
            strokes,
            stroke,
            effects,
            corners,
            constraints,
            layout,
            child_layout,
            clip,
            is_mask,
            mask_type,
            show_mask,
            repeat,
            grids,
            guides,
            exports,
            interactions,
            motion,
            overflow,
            scroll_position,
            styles,
            bound,
            var_modes,
            scale_factor,
            bool_op,
            constrain_proportions,
            source,
            exposed,
            dev_status,
            dev_changed,
            dev_note,
            overrides,
            prop_refs,
            plugin_data,
            annotations,
            code_links,
            docs_url,
            dev_resources,
            measurements,
            board,
            markdown,
        } = Flat::deserialize(d)?;
        let rare = NodeRare {
            mask_type,
            show_mask,
            repeat,
            grids,
            guides,
            exports,
            interactions,
            motion,
            overflow,
            scroll_position,
            var_modes,
            scale_factor,
            bool_op,
            constrain_proportions,
            exposed,
            dev_status,
            dev_changed,
            dev_note,
            plugin_data,
            annotations,
            code_links,
            docs_url,
            dev_resources,
            measurements,
            board,
        };
        // Most layers set none of these, and then share the one copy.
        let rare = if rare == NodeRare::default() { NodeRare::none() } else { Shared::new(rare) };
        let look = Shared::new(NodeLook {
            fills,
            strokes,
            stroke,
            effects,
            corners,
            constraints,
            layout,
            child_layout,
            clip,
            styles,
            bound,
            prop_refs,
            rare,
        });
        Ok(Node {
            id,
            guid,
            name,
            kind,
            parent,
            children,
            visible,
            locked,
            is_mask,
            opacity,
            blend,
            transform,
            width,
            height,
            source,
            overrides,
            markdown,
            look,
        })
    }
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

fn omit<T: Default + PartialEq>(v: &&T) -> bool {
    is_default(*v)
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
