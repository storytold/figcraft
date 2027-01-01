//! Structural equality, canonical vector keys, and single-source field mapping for compact
//! `.figcraft` mirror deltas.
//!
//! `Paint` ignores `color_alpha` in `PartialEq`, and IEEE-754 equates `-0.0` with `0.0`.
//! Float and paint fields therefore compare bit-for-bit or via serialized JSON so mirror
//! encoding never drops data that full `document.json` preserves.

use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::anim::motion::NodeMotion;
use figcraft_doc::color::{BlendMode, Paint, PaintKind};
use figcraft_doc::geom::Affine;
use figcraft_doc::proto::{Interaction, Overflow, ScrollPosition};
use figcraft_doc::{
    Annotation, AutoLayout, BoardItem, BoolOp, ChildLayout, CodeLink, CollectionId, Constraints, Corners, DevResource, DevStatus, Effect,
    ExportSetting, Guide, LAYER_BYTES, LayoutGrid, LetterSpacing, LineHeight, MaskType, Measurement, ModeId, Node, NodeFields, NodeGuid, NodeKind,
    NodeLook, NodeRare, Region, Repeat, Segment, Shared, StrokeProps, StyleRefs, TextData, TextStyle, VariableId, VectorNetwork, Vertex,
};
use serde::Serialize;
use serde::de::MapAccess;
use serde::ser::SerializeMap;

use super::decode::CompactMirror;

/// Which part of a layer holds a field (see [`Node`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Part {
    /// [`Node`] itself: every copy has its own.
    Layer,
    Look,
    Rare,
}

/// Which parts a mirror has besides the layer itself; the others it shares with its source.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct OwnParts {
    pub(super) look: bool,
    pub(super) rare: bool,
}

impl OwnParts {
    /// What a layer that shares nothing has.
    pub(super) const ALL: Self = Self { look: true, rare: true };

    fn has(self, part: Part) -> bool {
        match part {
            Part::Layer => true,
            Part::Look => self.look,
            Part::Rare => self.rare,
        }
    }

    /// Writing to `part` makes it, and what points at it, the mirror's own.
    fn add(&mut self, part: Part) {
        self.look |= part != Part::Layer;
        self.rare |= part == Part::Rare;
    }

    /// These and what opening the document, or the first edit after it, gives `node`: the values its
    /// variables have by then, and its text style's link to each character. Both write to its look.
    fn once_open(self, node: &Node) -> Self {
        Self { look: self.look || !node.bound.is_empty() || node.links_text_style_by_layer(), ..self }
    }
}

/// Defines `MirrorPatch` plus mirror diff-serialization, streaming field deserialization, and
/// patch application from one field table so adding or editing a field keeps all paths in lockstep.
///
/// Every mirror of a file is held as a patch until its source is known, and most differ from it in a
/// few fields: a field few mirrors carry is `boxed` (a pointer each). Fields are written in the
/// table's order, so the boxed ones are two lists. Each is listed with the [`Part`] of the layer that
/// holds it.
macro_rules! compact_mirror_fields {
    (
        boxed: [ $( $bkey:literal => $bpart:ident $bfield:ident : $bty:ty => $beq:ident ),* $(,)? ],
        value: [ $( $vkey:literal => $vpart:ident $vfield:ident : $vty:ty => $veq:ident ),* $(,)? ],
        boxed_too: [ $( $ckey:literal => $cpart:ident $cfield:ident : $cty:ty => $ceq:ident ),* $(,)? ]
    ) => {
        #[derive(Default)]
        pub(super) struct MirrorPatch {
            pub(super) guides: Option<Vec<Guide>>,
            $( pub(super) $bfield: Option<Box<$bty>>, )*
            $( pub(super) $vfield: Option<$vty>, )*
            $( pub(super) $cfield: Option<Box<$cty>>, )*
        }

        /// Write the fields that differ. One at the same address in both is in a part the two layers share.
        pub(super) fn serialize_mirror_diff_fields<S: SerializeMap>(
            map: &mut S,
            src: &Node,
            node: &Node,
        ) -> Result<(), S::Error> {
            if !std::ptr::eq(&node.guides, &src.guides) && !eq_vec_exact(&node.guides, &src.guides) {
                map.serialize_entry("guides", &node.guides)?;
            }
            $(
                if !std::ptr::eq(&node.$bfield, &src.$bfield) && !$beq(&node.$bfield, &src.$bfield) {
                    map.serialize_entry($bkey, &node.$bfield)?;
                }
            )*
            $(
                if !std::ptr::eq(&node.$vfield, &src.$vfield) && !$veq(&node.$vfield, &src.$vfield) {
                    map.serialize_entry($vkey, &node.$vfield)?;
                }
            )*
            $(
                if !std::ptr::eq(&node.$cfield, &src.$cfield) && !$ceq(&node.$cfield, &src.$cfield) {
                    map.serialize_entry($ckey, &node.$cfield)?;
                }
            )*
            Ok(())
        }

        pub(super) fn deserialize_patch_field<'de, A: MapAccess<'de>>(
            key: &str,
            map: &mut A,
            patch: &mut MirrorPatch,
        ) -> Result<bool, A::Error> {
            if key == "guides" {
                let list = map.next_value::<Vec<Guide>>()?;
                patch.guides.get_or_insert_with(Vec::new).extend(list);
                return Ok(true);
            }
            match key {
                $(
                    $bkey => {
                        patch.$bfield = Some(Box::new(map.next_value::<$bty>()?));
                        Ok(true)
                    }
                )*
                $(
                    $ckey => {
                        patch.$cfield = Some(Box::new(map.next_value::<$cty>()?));
                        Ok(true)
                    }
                )*
                $(
                    $vkey => {
                        patch.$vfield = Some(map.next_value::<$vty>()?);
                        Ok(true)
                    }
                )*
                _ => Ok(false),
            }
        }

        /// The parts a mirror gets of its own from the fields its patch writes.
        pub(super) fn patch_parts(patch: &MirrorPatch) -> OwnParts {
            let mut own = OwnParts::default();
            if patch.guides.is_some() {
                own.add(Part::Rare);
            }
            $( if patch.$bfield.is_some() { own.add(Part::$bpart); } )*
            $( if patch.$vfield.is_some() { own.add(Part::$vpart); } )*
            $( if patch.$cfield.is_some() { own.add(Part::$cpart); } )*
            own
        }

        /// [`patch_parts`] of the patch [`serialize_mirror_diff_fields`] writes for `node`.
        pub(super) fn diff_parts(src: &Node, node: &Node) -> OwnParts {
            let mut own = OwnParts::default();
            if node.look.ptr_eq(&src.look) {
                return own;
            }
            if !std::ptr::eq(&node.guides, &src.guides) && !eq_vec_exact(&node.guides, &src.guides) {
                own.add(Part::Rare);
            }
            $( if !own.has(Part::$bpart) && !std::ptr::eq(&node.$bfield, &src.$bfield) && !$beq(&node.$bfield, &src.$bfield) { own.add(Part::$bpart); } )*
            $( if !own.has(Part::$vpart) && !std::ptr::eq(&node.$vfield, &src.$vfield) && !$veq(&node.$vfield, &src.$vfield) { own.add(Part::$vpart); } )*
            $( if !own.has(Part::$cpart) && !std::ptr::eq(&node.$cfield, &src.$cfield) && !$ceq(&node.$cfield, &src.$cfield) { own.add(Part::$cpart); } )*
            own
        }

        /// For each field, the part it is in and a patch that writes only it, with `node`'s value.
        #[cfg(test)]
        fn patches_of_one_field(node: &Node) -> Vec<(&'static str, Part, MirrorPatch)> {
            let mut out = vec![("guides", Part::Rare, MirrorPatch { guides: Some(node.guides.clone()), ..Default::default() })];
            $( out.push(($bkey, Part::$bpart, MirrorPatch { $bfield: Some(Box::new(node.$bfield.clone())), ..Default::default() })); )*
            $( out.push(($vkey, Part::$vpart, MirrorPatch { $vfield: Some(node.$vfield.clone()), ..Default::default() })); )*
            $( out.push(($ckey, Part::$cpart, MirrorPatch { $cfield: Some(Box::new(node.$cfield.clone())), ..Default::default() })); )*
            out
        }

        pub(super) fn apply_mirror_patch(node: &mut Node, patch: MirrorPatch) {
            if let Some(guides) = patch.guides {
                node.guides = guides;
            }
            $(
                if let Some(v) = patch.$bfield {
                    node.$bfield = *v;
                }
            )*
            $(
                if let Some(v) = patch.$cfield {
                    node.$cfield = *v;
                }
            )*
            $(
                if let Some(v) = patch.$vfield {
                    node.$vfield = v;
                }
            )*
        }

        pub(super) fn apply_full_patch(node: &mut Node, patch: MirrorPatch) {
            apply_mirror_patch(node, patch);
        }
    };
}

compact_mirror_fields! {
    boxed: [
        "stroke" => Look stroke: StrokeProps => eq_stroke,
        "child_layout" => Look child_layout: ChildLayout => eq_child_layout,
        "styles" => Look styles: StyleRefs => eq_plain,
    ],
    value: [
        "guid" => Layer guid: NodeGuid => eq_plain,
        "name" => Layer name: String => eq_plain,
        "visible" => Layer visible: bool => eq_plain,
        "locked" => Layer locked: bool => eq_plain,
        "opacity" => Layer opacity: f32 => eq_f32,
        "blend" => Layer blend: BlendMode => eq_plain,
        "transform" => Layer transform: Affine => eq_affine,
        "width" => Layer width: f64 => eq_f64,
        "height" => Layer height: f64 => eq_f64,
    ],
    boxed_too: [
        "fills" => Look fills: Vec<Paint> => eq_paint_vec,
        "strokes" => Look strokes: Vec<Paint> => eq_paint_vec,
        "effects" => Look effects: Vec<Effect> => eq_vec_exact,
        "corners" => Look corners: Corners => eq_corners,
        "constraints" => Look constraints: Constraints => eq_plain,
        "layout" => Look layout: Option<AutoLayout> => eq_opt_exact,
        "clip" => Look clip: bool => eq_plain,
        "is_mask" => Layer is_mask: bool => eq_plain,
        "mask_type" => Rare mask_type: MaskType => eq_plain,
        "show_mask" => Rare show_mask: bool => eq_plain,
        "repeat" => Rare repeat: Option<Box<Repeat>> => eq_plain,
        "grids" => Rare grids: Vec<LayoutGrid> => eq_vec_exact,
        "exports" => Rare exports: Vec<ExportSetting> => eq_vec_exact,
        "interactions" => Rare interactions: Vec<Interaction> => eq_vec_exact,
        "motion" => Rare motion: NodeMotion => eq_exact,
        "overflow" => Rare overflow: Overflow => eq_plain,
        "scroll_position" => Rare scroll_position: ScrollPosition => eq_scroll_position,
        "bound" => Look bound: BTreeMap<String, VariableId> => eq_plain,
        "var_modes" => Rare var_modes: BTreeMap<CollectionId, ModeId> => eq_plain,
        "scale_factor" => Rare scale_factor: f64 => eq_f64,
        "bool_op" => Rare bool_op: Option<BoolOp> => eq_plain,
        "constrain_proportions" => Rare constrain_proportions: bool => eq_plain,
        "exposed" => Rare exposed: bool => eq_plain,
        "dev_status" => Rare dev_status: DevStatus => eq_plain,
        "dev_changed" => Rare dev_changed: bool => eq_plain,
        "dev_note" => Rare dev_note: String => eq_plain,
        "overrides" => Layer overrides: BTreeSet<String> => eq_plain,
        "prop_refs" => Look prop_refs: BTreeMap<String, String> => eq_plain,
        "plugin_data" => Rare plugin_data: BTreeMap<String, String> => eq_plain,
        "annotations" => Rare annotations: Vec<Annotation> => eq_vec_exact,
        "code_links" => Rare code_links: Vec<CodeLink> => eq_plain,
        "dev_resources" => Rare dev_resources: Vec<DevResource> => eq_plain,
        "measurements" => Rare measurements: Vec<Measurement> => eq_vec_exact,
        "board" => Rare board: Option<BoardItem> => eq_opt_exact,
        "markdown" => Layer markdown: Option<Shared<String>> => eq_plain,
        "docs_url" => Rare docs_url: Option<Shared<String>> => eq_plain,
    ]
}

/// Fails to compile if a new field is added to `figcraft_doc::Node` without updating
/// `compact_mirror_fields!`.
#[allow(dead_code)]
fn every_node_field_visited(n: &Node) {
    let NodeFields {
        id: _,
        guid: _,
        name: _,
        kind: _,
        parent: _,
        children: _,
        visible: _,
        locked: _,
        opacity: _,
        blend: _,
        transform: _,
        width: _,
        height: _,
        fills: _,
        strokes: _,
        stroke: _,
        effects: _,
        corners: _,
        constraints: _,
        layout: _,
        child_layout: _,
        clip: _,
        is_mask: _,
        mask_type: _,
        show_mask: _,
        repeat: _,
        grids: _,
        guides: _,
        exports: _,
        interactions: _,
        motion: _,
        overflow: _,
        scroll_position: _,
        styles: _,
        bound: _,
        var_modes: _,
        scale_factor: _,
        bool_op: _,
        constrain_proportions: _,
        source: _,
        exposed: _,
        dev_status: _,
        dev_changed: _,
        dev_note: _,
        overrides: _,
        prop_refs: _,
        plugin_data: _,
        annotations: _,
        code_links: _,
        docs_url: _,
        dev_resources: _,
        measurements: _,
        board: _,
        markdown: _,
    } = n.fields();
}

use sha2::Digest;

/// Streaming SHA-256 fingerprint of a finite non-empty `VectorNetwork` without buffering its JSON.
pub(super) fn vector_fingerprint(net: &VectorNetwork) -> Option<[u8; 32]> {
    struct HashWriter(sha2::Sha256);
    impl std::io::Write for HashWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.update(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    if net.vertices.is_empty() || !is_finite_network(net) {
        return None;
    }
    let mut w = HashWriter(sha2::Sha256::new());
    serde_json::to_writer(&mut w, net).ok()?;
    Some(w.0.finalize().into())
}

/// Whether every float in `net` is finite (non-finite networks stay inline so `FiniteValue`
/// sanitizes them directly).
pub(super) fn is_finite_network(net: &VectorNetwork) -> bool {
    let verts_ok = net.vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite() && v.radius.is_finite());
    let segs_ok = net.segments.iter().all(|s| {
        s.ta.0.is_finite()
            && s.ta.1.is_finite()
            && s.tb.0.is_finite()
            && s.tb.1.is_finite()
            && s.stroke.is_none_or(|edge| {
                edge.weight.is_none_or(f64::is_finite) && edge.color.is_none_or(|c| [c.r, c.g, c.b, c.a].into_iter().all(f32::is_finite))
            })
    });
    let regs_ok = net.regions.iter().all(is_finite_region);
    verts_ok && segs_ok && regs_ok
}

fn is_finite_region(r: &Region) -> bool {
    let space_ok =
        r.paint_space.is_none_or(|ps| ps.width.is_finite() && ps.height.is_finite() && ps.transform.as_coeffs().iter().all(|c| c.is_finite()));
    let fills_ok = r.fills.as_ref().is_none_or(|fs| fs.iter().all(is_finite_paint));
    space_ok && fills_ok
}

fn is_finite_paint(p: &Paint) -> bool {
    if !p.opacity.is_finite() || !p.color_alpha.is_finite() {
        return false;
    }
    match &p.kind {
        PaintKind::Solid { color } => color.r.is_finite() && color.g.is_finite() && color.b.is_finite() && color.a.is_finite(),
        _ => serde_json::to_vec(&p.kind).is_ok(),
    }
}

fn est_paint_bytes(p: &Paint) -> usize {
    let extra = match &p.kind {
        PaintKind::Gradient(g) => g.stops.len().saturating_mul(32),
        PaintKind::Image(img) => img.image.len() + img.rendition.as_ref().map_or(0, |r| r.original.len() + r.image.len()),
        PaintKind::Solid { .. } | PaintKind::Pattern(_) => 0,
    };
    std::mem::size_of::<Paint>().saturating_add(extra)
}

fn est_paint_slice_bytes(paints: &[Paint]) -> usize {
    paints.iter().fold(0usize, |acc, p| acc.saturating_add(est_paint_bytes(p)))
}

/// Conservative heap byte estimate for one `VectorNetwork`.
pub(super) fn est_vector_bytes(net: &VectorNetwork) -> usize {
    let loops: usize = net.regions.iter().map(|r| r.loops.iter().map(|l| l.len().saturating_mul(8)).sum::<usize>()).sum();
    let region_fills: usize = net.regions.iter().filter_map(|r| r.fills.as_deref()).map(est_paint_slice_bytes).fold(0usize, usize::saturating_add);
    net.vertices
        .len()
        .saturating_mul(std::mem::size_of::<Vertex>())
        .saturating_add(net.segments.len().saturating_mul(std::mem::size_of::<Segment>()))
        .saturating_add(net.regions.len().saturating_mul(std::mem::size_of::<Region>()))
        .saturating_add(loops)
        .saturating_add(region_fills)
}

/// Conservative byte estimate for one materialized `Node` that shares nothing.
pub(super) fn est_node_bytes(node: &Node) -> usize {
    est_own_bytes(node, OwnParts::ALL)
}

/// What `node` is charged when it has only the parts `own` for itself: of the parts it shares, all
/// but their fixed size. Their lists, its text and its vector count for every layer, shared or not:
/// each of them could be long, and an edit, or opening the document, can give a layer its own.
fn est_own_bytes(node: &Node, own: OwnParts) -> usize {
    est_parts_bytes(node, own).saturating_add(est_content_bytes(&node.kind))
}

/// [`est_own_bytes`] without the text or vector.
fn est_parts_bytes(node: &Node, own: OwnParts) -> usize {
    est_layer_bytes(node)
        .saturating_add(if own.look { size_of::<NodeLook>() } else { 0 })
        .saturating_add(if own.rare { size_of::<NodeRare>() } else { 0 })
        .saturating_add(est_look_list_bytes(&node.look))
        .saturating_add(est_rare_list_bytes(&node.look.rare))
}

/// What reading a mirror takes until its source is known: its record, with the fields it writes.
fn est_record_bytes(own: OwnParts) -> usize {
    size_of::<CompactMirror>()
        .saturating_add(if own.look { size_of::<NodeLook>() } else { 0 })
        .saturating_add(if own.rare { size_of::<NodeRare>() } else { 0 })
        .min(LAYER_BYTES)
}

/// What a mirror that gets `own` parts takes while it is read, in the order the reader reaches each
/// step: its record, then the copy of `src` made to write the patch to, then the layer itself. The
/// reader charges each step what it adds to the one before, so in all the mirror is charged the
/// largest: [`total`](Self::total), which the writer counts on.
pub(super) struct MirrorCharge {
    /// Charged so far.
    charged: usize,
}

impl MirrorCharge {
    /// The charge for the record: the first to make.
    pub(super) fn record(own: OwnParts) -> (Self, usize) {
        let bytes = est_record_bytes(own);
        (Self { charged: bytes }, bytes)
    }

    /// What the copy of `src` adds. Its text or vector is never copied, only replaced.
    pub(super) fn copy(&mut self, src: &Node, own: OwnParts) -> usize {
        self.raise_to(est_parts_bytes(src, own))
    }

    /// What the finished layer adds.
    pub(super) fn layer(&mut self, node: &Node, own: OwnParts) -> usize {
        self.raise_to(est_own_bytes(node, own.once_open(node)))
    }

    /// All a mirror of `src` that reads back as `node` is charged.
    pub(super) fn total(src: &Node, node: &Node, own: OwnParts) -> usize {
        let (mut charge, _) = Self::record(own);
        charge.copy(src, own);
        charge.layer(node, own);
        charge.charged
    }

    fn raise_to(&mut self, bytes: usize) -> usize {
        let more = bytes.saturating_sub(self.charged);
        self.charged = self.charged.saturating_add(more);
        more
    }
}

/// A layer's text or vector.
fn est_content_bytes(kind: &NodeKind) -> usize {
    match kind {
        NodeKind::Vector { network } => est_vector_bytes(network),
        NodeKind::Text(t) => t
            .characters
            .len()
            .saturating_add(t.runs.len().saturating_mul(size_of::<figcraft_doc::StyleRun>()))
            .saturating_add(t.paragraphs.len().saturating_mul(16)),
        _ => 0,
    }
}

/// What every layer has of its own, copies too.
fn est_layer_bytes(node: &Node) -> usize {
    let kind_extra = match &node.kind {
        NodeKind::Component { description, props, prop_order } => {
            description.len().saturating_add(props.len().saturating_mul(64)).saturating_add(prop_order.len().saturating_mul(24))
        }
        NodeKind::ComponentSet { description } => description.len(),
        NodeKind::Instance { props, .. } => props.len().saturating_mul(64),
        _ => 0,
    };
    size_of::<Node>()
        .saturating_add(node.name.len())
        .saturating_add(node.children.len().saturating_mul(8))
        .saturating_add(node.overrides.iter().map(|s| s.len().saturating_add(32)).sum::<usize>())
        .saturating_add(kind_extra)
}

fn est_look_list_bytes(look: &NodeLook) -> usize {
    let bound_bytes: usize = look.bound.iter().map(|(k, v)| k.len().saturating_add(v.len()).saturating_add(64)).sum();
    let prop_refs_bytes: usize = look.prop_refs.iter().map(|(k, v)| k.len().saturating_add(v.len()).saturating_add(48)).sum();
    est_paint_slice_bytes(&look.fills)
        .saturating_add(est_paint_slice_bytes(&look.strokes))
        .saturating_add(look.effects.len().saturating_mul(size_of::<Effect>()))
        .saturating_add(bound_bytes)
        .saturating_add(prop_refs_bytes)
}

fn est_rare_list_bytes(rare: &NodeRare) -> usize {
    let var_modes_bytes: usize = rare.var_modes.iter().map(|(k, v)| k.len().saturating_add(v.len()).saturating_add(64)).sum();
    let plugin_bytes: usize = rare.plugin_data.iter().map(|(k, v)| k.len().saturating_add(v.len()).saturating_add(48)).sum();
    let ann_bytes: usize = rare
        .annotations
        .iter()
        .map(|a| a.label.len().saturating_add(a.properties.iter().map(String::len).sum::<usize>()).saturating_add(size_of::<Annotation>()))
        .sum();
    let links_bytes: usize = rare
        .code_links
        .iter()
        .map(|c| {
            c.language
                .len()
                .saturating_add(c.import_path.len())
                .saturating_add(c.name.len())
                .saturating_add(c.template.len())
                .saturating_add(c.source.len())
                .saturating_add(c.notes.len())
                .saturating_add(size_of::<CodeLink>())
        })
        .sum();
    let resources_bytes: usize =
        rare.dev_resources.iter().map(|r| r.url.len().saturating_add(r.name.len()).saturating_add(size_of::<DevResource>())).sum();
    rare.dev_note
        .len()
        .saturating_add(rare.docs_url.as_deref().map_or(0, String::len))
        .saturating_add(var_modes_bytes)
        .saturating_add(plugin_bytes)
        .saturating_add(ann_bytes)
        .saturating_add(links_bytes)
        .saturating_add(resources_bytes)
}

#[inline]
fn eq_plain<T: PartialEq>(a: &T, b: &T) -> bool {
    a == b
}

#[inline]
fn eq_f64(a: &f64, b: &f64) -> bool {
    a.to_bits() == b.to_bits()
}

#[inline]
fn eq_f32(a: &f32, b: &f32) -> bool {
    a.to_bits() == b.to_bits()
}

#[inline]
fn eq_affine(a: &Affine, b: &Affine) -> bool {
    a.as_coeffs().iter().zip(b.as_coeffs()).all(|(x, y)| x.to_bits() == y.to_bits())
}

fn eq_opt_f64(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => eq_f64(&x, &y),
        _ => false,
    }
}

fn eq_corners(a: &Corners, b: &Corners) -> bool {
    let Corners { radii: ra, smoothing: sa, style: sta } = a;
    let Corners { radii: rb, smoothing: sb, style: stb } = b;
    ra.iter().zip(rb).all(|(x, y)| eq_f64(x, y)) && eq_f64(sa, sb) && sta == stb
}

fn eq_child_layout(a: &ChildLayout, b: &ChildLayout) -> bool {
    a.sizing_h == b.sizing_h
        && a.sizing_v == b.sizing_v
        && a.absolute == b.absolute
        && eq_opt_f64(a.min_w, b.min_w)
        && eq_opt_f64(a.max_w, b.max_w)
        && eq_opt_f64(a.min_h, b.min_h)
        && eq_opt_f64(a.max_h, b.max_h)
        && a.grid_column == b.grid_column
        && a.grid_row == b.grid_row
        && a.grid_column_span == b.grid_column_span
        && a.grid_row_span == b.grid_row_span
}

fn eq_scroll_position(a: &ScrollPosition, b: &ScrollPosition) -> bool {
    a == b
}

fn eq_stroke(a: &StrokeProps, b: &StrokeProps) -> bool {
    if !eq_f64(&a.weight, &b.weight)
        || a.align != b.align
        || a.cap_start != b.cap_start
        || a.cap_end != b.cap_end
        || a.join != b.join
        || !eq_f64(&a.miter_limit, &b.miter_limit)
        || a.dash_cap != b.dash_cap
        || a.dashes.len() != b.dashes.len()
        || !a.dashes.iter().zip(&b.dashes).all(|(x, y)| eq_f64(x, y))
    {
        return false;
    }
    let sides_ok = match (a.sides, b.sides) {
        (None, None) => true,
        (Some(x), Some(y)) => x.iter().zip(&y).all(|(l, r)| eq_f64(l, r)),
        _ => false,
    };
    sides_ok && eq_opt_exact(&a.width_profile, &b.width_profile) && eq_opt_exact(&a.brush, &b.brush) && eq_opt_exact(&a.dynamic, &b.dynamic)
}

fn eq_json<T: Serialize + ?Sized>(a: &T, b: &T) -> bool {
    matches!((serde_json::to_vec(a), serde_json::to_vec(b)), (Ok(x), Ok(y)) if x == y)
}

fn eq_exact<T: Serialize + PartialEq>(a: &T, b: &T) -> bool {
    a == b && eq_json(a, b)
}

fn eq_vec_exact<T: Serialize + PartialEq>(a: &[T], b: &[T]) -> bool {
    (a.is_empty() && b.is_empty()) || (a == b && eq_json(a, b))
}

fn eq_opt_exact<T: Serialize + PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x == y && eq_json(x, y),
        _ => false,
    }
}

fn eq_paint(a: &Paint, b: &Paint) -> bool {
    if a.visible != b.visible
        || a.show_in_export != b.show_in_export
        || a.blend != b.blend
        || !eq_f32(&a.opacity, &b.opacity)
        || !eq_f32(&a.color_alpha, &b.color_alpha)
    {
        return false;
    }
    match (&a.kind, &b.kind) {
        (PaintKind::Solid { color: ca }, PaintKind::Solid { color: cb }) => {
            eq_f32(&ca.r, &cb.r) && eq_f32(&ca.g, &cb.g) && eq_f32(&ca.b, &cb.b) && eq_f32(&ca.a, &cb.a)
        }
        _ => a.kind == b.kind && eq_json(&a.kind, &b.kind),
    }
}

fn eq_paint_vec(a: &[Paint], b: &[Paint]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| eq_paint(x, y))
}

fn eq_vertex(a: &Vertex, b: &Vertex) -> bool {
    eq_f64(&a.x, &b.x) && eq_f64(&a.y, &b.y) && eq_f64(&a.radius, &b.radius) && a.mirror == b.mirror && a.cap == b.cap && a.join == b.join
}

fn eq_segment(a: &Segment, b: &Segment) -> bool {
    a.a == b.a
        && a.b == b.b
        && eq_f64(&a.ta.0, &b.ta.0)
        && eq_f64(&a.ta.1, &b.ta.1)
        && eq_f64(&a.tb.0, &b.tb.0)
        && eq_f64(&a.tb.1, &b.tb.1)
        && a.stroke.map(|s| s.to_bits()) == b.stroke.map(|s| s.to_bits())
}

fn eq_region(a: &Region, b: &Region) -> bool {
    let fills_ok = match (&a.fills, &b.fills) {
        (None, None) => true,
        (Some(fa), Some(fb)) => eq_paint_vec(fa, fb),
        _ => false,
    };
    let space_ok = match (a.paint_space, b.paint_space) {
        (None, None) => true,
        (Some(pa), Some(pb)) => eq_f64(&pa.width, &pb.width) && eq_f64(&pa.height, &pb.height) && eq_affine(&pa.transform, &pb.transform),
        _ => false,
    };
    a.winding == b.winding && a.loops == b.loops && fills_ok && space_ok && a.fill_style == b.fill_style && a.bound == b.bound
}

pub(super) fn exact_vector_network_eq(a: &VectorNetwork, b: &VectorNetwork) -> bool {
    a.vertices.len() == b.vertices.len()
        && a.segments.len() == b.segments.len()
        && a.regions.len() == b.regions.len()
        && a.vertices.iter().zip(&b.vertices).all(|(x, y)| eq_vertex(x, y))
        && a.segments.iter().zip(&b.segments).all(|(x, y)| eq_segment(x, y))
        && a.regions.iter().zip(&b.regions).all(|(x, y)| eq_region(x, y))
}

fn eq_line_height(a: LineHeight, b: LineHeight) -> bool {
    match (a, b) {
        (LineHeight::Auto, LineHeight::Auto) => true,
        (LineHeight::Pixels(x), LineHeight::Pixels(y)) | (LineHeight::Percent(x), LineHeight::Percent(y)) => eq_f64(&x, &y),
        _ => false,
    }
}

fn eq_letter_spacing(a: LetterSpacing, b: LetterSpacing) -> bool {
    match (a, b) {
        (LetterSpacing::Pixels(x), LetterSpacing::Pixels(y)) | (LetterSpacing::Percent(x), LetterSpacing::Percent(y)) => eq_f64(&x, &y),
        _ => false,
    }
}

fn eq_text_style(a: &TextStyle, b: &TextStyle) -> bool {
    if a.font_family != b.font_family
        || a.font_style != b.font_style
        || !eq_f64(&a.font_size, &b.font_size)
        || !eq_line_height(a.line_height, b.line_height)
        || !eq_letter_spacing(a.letter_spacing, b.letter_spacing)
        || a.decoration != b.decoration
        || a.case != b.case
        || a.position != b.position
        || a.link != b.link
        || a.style_id != b.style_id
        || a.variations.len() != b.variations.len()
        || !a.variations.iter().zip(&b.variations).all(|((ka, va), (kb, vb))| ka == kb && eq_f64(va, vb))
    {
        return false;
    }
    let fills_ok = match (&a.fills, &b.fills) {
        (None, None) => true,
        (Some(fa), Some(fb)) => eq_paint_vec(fa, fb),
        _ => false,
    };
    fills_ok && eq_opt_exact(&a.decoration_look, &b.decoration_look)
}

fn eq_text_data(a: &TextData, b: &TextData) -> bool {
    a.characters == b.characters
        && eq_text_style(&a.style, &b.style)
        && a.auto_resize == b.auto_resize
        && a.align_h == b.align_h
        && a.align_v == b.align_v
        && eq_f64(&a.paragraph_spacing, &b.paragraph_spacing)
        && eq_f64(&a.paragraph_indent, &b.paragraph_indent)
        && a.list == b.list
        && a.paragraphs == b.paragraphs
        && eq_f64(&a.list_spacing, &b.list_spacing)
        && a.hanging_punctuation == b.hanging_punctuation
        && a.hanging_list == b.hanging_list
        && a.leading_trim == b.leading_trim
        && a.max_lines == b.max_lines
        && a.wrap_style == b.wrap_style
        && a.features == b.features
        && eq_vec_exact(&a.runs, &b.runs)
        && eq_opt_exact(&a.path, &b.path)
        && eq_opt_exact(&a.saved_breaks, &b.saved_breaks)
        && eq_opt_exact(&a.saved_size, &b.saved_size)
}

pub(super) fn exact_kind_eq(a: &NodeKind, b: &NodeKind) -> bool {
    match (a, b) {
        (NodeKind::Frame, NodeKind::Frame)
        | (NodeKind::Group, NodeKind::Group)
        | (NodeKind::Rectangle, NodeKind::Rectangle)
        | (NodeKind::Line, NodeKind::Line)
        | (NodeKind::Slice, NodeKind::Slice) => true,
        (NodeKind::Vector { network: na }, NodeKind::Vector { network: nb }) => exact_vector_network_eq(na, nb),
        (NodeKind::Text(ta), NodeKind::Text(tb)) => eq_text_data(ta, tb),
        _ => eq_exact(a, b),
    }
}

#[cfg(test)]
#[test]
fn a_field_a_mirror_writes_gives_it_the_part_its_charge_counts() {
    // A field listed under a part too small would let a small file take more memory than its budget.
    let src = Node::new(figcraft_doc::NodeId(1), NodeKind::Rectangle, "Source", 0.0, 0.0);
    for (key, part, patch) in patches_of_one_field(&src) {
        let own = patch_parts(&patch);
        let mut copy = src.clone();
        apply_mirror_patch(&mut copy, patch);
        let (look, rare) = (!copy.look.ptr_eq(&src.look), !copy.look.rare.ptr_eq(&src.look.rare));
        assert_eq!((own.look, own.rare), (look, rare), "`{key}` is listed under {part:?}");
        assert!(own.has(part), "`{key}`");
    }
}
