//! Finding layers whose shared parts hold the same.

use crate::NodeId;
use crate::node::{Node, NodeGuid, NodeKind, NodeLook};
use crate::shared::Shared;
use figcraft_color::BlendMode;
use figcraft_geom::Affine;
use std::collections::BTreeSet;

/// Whether two looks are the same down to what a file holds, so one can stand in for the other.
/// `==` alone isn't enough: it leaves out the alpha a paint's colour had, and takes `-0.0` for `0.0`.
pub fn same_look(a: &Shared<NodeLook>, b: &Shared<NodeLook>) -> bool {
    a.ptr_eq(b) || (**a == **b && matches!((look_json(a), look_json(b)), (Some(a), Some(b)) if a == b))
}

/// What a file holds of `look`: the JSON of a layer with nothing else to it.
fn look_json(look: &Shared<NodeLook>) -> Option<Vec<u8>> {
    let layer = Node {
        id: NodeId(0),
        guid: NodeGuid::ZERO,
        name: String::new(),
        kind: NodeKind::Group,
        parent: None,
        children: Vec::new(),
        visible: true,
        locked: false,
        is_mask: false,
        opacity: 1.0,
        blend: BlendMode::PassThrough,
        transform: Affine::IDENTITY,
        width: 0.0,
        height: 0.0,
        source: None,
        overrides: BTreeSet::new(),
        markdown: None,
        look: look.clone(),
    };
    serde_json::to_vec(&layer).ok()
}
