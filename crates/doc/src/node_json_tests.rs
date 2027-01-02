//! A layer keeps its fields in three parts; its JSON holds them side by side, as it always has.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_geom::Affine;

use crate::anim::motion::{AnimProperty, AnimValue};
use crate::proto::{Interaction, Overflow, ScrollPosition};
use crate::*;

/// A layer with no field at its default.
fn every_field_set() -> Node {
    let mut n = Node::new(NodeId(7), NodeKind::BooleanOp { op: BoolOp::Subtract }, "Every field", 40.0, 30.0);
    n.guid = NodeGuid(0xAB);
    n.parent = Some(NodeId(2));
    n.children = vec![NodeId(8)];
    (n.visible, n.locked, n.opacity, n.blend) = (false, true, 0.5, BlendMode::Multiply);
    n.transform = Affine::translate((3.0, 4.0));
    n.fills = vec![Paint { color_alpha: 0.25, ..Paint::solid(Color::BLACK) }];
    n.strokes = vec![Paint::solid(Color::WHITE)];
    n.stroke.weight = 3.0;
    n.effects = vec![Effect { kind: EffectKind::LayerBlur(Blur::default()), visible: true }];
    n.corners.radii = [1.0, 2.0, 3.0, 4.0];
    n.constraints.horizontal = HConstraint::Scale;
    n.layout = Some(AutoLayout::default());
    n.child_layout.min_w = Some(5.0);
    n.clip = true;
    (n.is_mask, n.mask_type, n.show_mask) = (true, MaskType::Luminance, true);
    n.repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 3, offset: 9.0 }));
    n.grids = vec![LayoutGrid::default()];
    n.guides = vec![Guide { vertical: true, offset: 12.0 }];
    n.exports = vec![ExportSetting::default()];
    n.interactions = vec![serde_json::from_value::<Interaction>(serde_json::json!({"actions": []})).unwrap()];
    n.motion.ensure_track(AnimProperty::Opacity).set_key(250, AnimValue::Scalar(0.5), None);
    (n.overflow, n.scroll_position) = (Overflow::Both, ScrollPosition::Sticky);
    n.styles.fill = Some("S:1".into());
    n.bound.insert("width".into(), "V:1".into());
    n.var_modes.insert("C:1".into(), "M:1".into());
    n.scale_factor = 2.0;
    n.bool_op = Some(BoolOp::Exclude);
    n.constrain_proportions = true;
    n.source = Some(NodeId(5));
    n.exposed = true;
    (n.dev_status, n.dev_changed, n.dev_note) = (DevStatus::Completed, true, "why".into());
    n.overrides.insert("fills".into());
    n.prop_refs.insert("visible".into(), "Show".into());
    n.plugin_data.insert("k".into(), "v".into());
    n.annotations = vec![Annotation { label: "note".into(), ..Default::default() }];
    n.code_links = vec![CodeLink { name: "Button".into(), ..Default::default() }];
    n.docs_url = Some("https://example.com".to_owned().into());
    n.dev_resources = vec![DevResource { url: "https://example.com".into(), name: "Docs".into() }];
    n.measurements = vec![Measurement { to: Some(NodeId(9)), side: None }];
    n.board = Some(BoardItem::Sticky { author: "me".into() });
    n.markdown = Some("# Title".to_owned().into());
    n
}

/// Every field a layer's JSON can have, in the order files have them (`kind` is flattened: its
/// `type`, then its own).
const KEYS: &str = "id guid name type op parent children visible locked opacity blend transform width height fills strokes stroke effects corners \
    constraints layout child_layout clip is_mask mask_type show_mask repeat grids guides exports interactions motion overflow scroll_position styles bound \
    var_modes scale_factor bool_op constrain_proportions source exposed dev_status dev_changed dev_note overrides prop_refs plugin_data annotations \
    code_links docs_url dev_resources measurements board markdown";

#[test]
fn a_layers_json_holds_every_field_side_by_side_and_reads_back_the_same() {
    let n = every_field_set();
    let json = serde_json::to_string(&n).unwrap();
    // The keys at the top level, in order.
    let mut at = 0;
    for key in KEYS.split_whitespace() {
        let found = json[at..].find(&format!("\"{key}\":")).unwrap_or_else(|| panic!("no `{key}` after byte {at}: {json}"));
        at += found;
    }
    let top: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&json).unwrap();
    assert_eq!(top.len(), KEYS.split_whitespace().count(), "{:?}", top.keys());
    let back: Node = serde_json::from_str(&json).unwrap();
    assert_eq!(back, n);
    // The same bytes: `==` on a paint leaves out its colour's own alpha.
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
}

#[test]
fn layers_read_without_rare_fields_share_one_copy_of_them() {
    let read = |v: serde_json::Value| serde_json::from_value::<Node>(v).unwrap();
    let a = read(serde_json::json!({"id": 1, "name": "a", "type": "rectangle", "width": 1.0, "height": 1.0}));
    let b = read(serde_json::json!({"id": 2, "name": "b", "type": "frame", "width": 1.0, "height": 1.0, "clip": true}));
    let c = read(serde_json::json!({"id": 3, "name": "c", "type": "frame", "width": 1.0, "height": 1.0, "show_mask": true}));
    assert_eq!((a.scale_factor, a.visible, a.opacity), (1.0, true, 1.0));
    assert!(a.look.rare.ptr_eq(&b.look.rare));
    assert!(c.show_mask && !a.show_mask && !c.look.rare.ptr_eq(&a.look.rare));
}
