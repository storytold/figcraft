//! The 3D transform effect's Design-panel settings, driven through egui headless: the rotation,
//! depth and origin fields and the backface checkbox each set the whole effect, keeping its other
//! values.

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, Pos2, pos2};
use figcraft_doc::{EffectKind, NodeId, Transform3D};
use figcraft_engine::Session;
use serde_json::json;

use crate::field_tests::type_into;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// The id `fx_field_in` gives effect `i`'s field `prop`.
fn field_id(i: usize, prop: &str) -> Id {
    Id::unique(("fx", prop, i))
}

/// Scroll the Design panel (over effect field `id`) until the field is well inside the test screen:
/// the effect settings sit below the fold.
fn scroll_to(u: &mut Ui, id: Id) {
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -300.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    for _ in 0..10 {
        let Some(p) = u.ctx.read_response(id.with("field")).map(|r| r.rect.center()) else { break };
        if p.y < 760.0 {
            break;
        }
        u.frame(vec![Event::PointerMoved(pos2(p.x, 500.0)), wheel.clone()]);
        // Let the scroll settle.
        for _ in 0..30 {
            u.frame(vec![]);
        }
    }
}

fn transform(u: &Ui, n: NodeId) -> Transform3D {
    match &u.app.session.doc().unwrap().node(n).unwrap().effects[0].kind {
        EffectKind::Transform3D(t) => t.clone(),
        other => panic!("expected a 3D transform, got {other:?}"),
    }
}

/// The middle of the checkbox labelled `label` in the AccessKit tree.
fn checkbox(u: &mut Ui, label: &str) -> Pos2 {
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.unwrap().nodes;
    nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::CheckBox && n.label() == Some(label))
        .filter_map(|(_, n)| n.bounds())
        .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .next()
        .unwrap_or_else(|| panic!("no checkbox {label:?}"))
}

/// A rectangle, its 3D transform effect added and its settings open in the Design panel.
fn setup() -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    (u, r)
}

/// One field at a time: the written field changes and every other value of the effect stays.
#[test]
fn a_transform3d_field_sets_the_whole_effect_and_keeps_its_other_values() {
    let (mut u, r) = setup();

    // Rotation Z.
    scroll_to(&mut u, field_id(0, "rotationZ"));
    type_into(&mut u, "Z", "45", Key::Enter);
    assert_eq!(transform(&u, r).rotation, [0.0, 0.0, 45.0]);

    // Depth, in document units, accepted above 100.
    scroll_to(&mut u, field_id(0, "depth"));
    type_into(&mut u, "Depth", "100", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.depth, t.rotation), (100.0, [0.0, 0.0, 45.0]));

    // Origin X is a percentage of the layer's own box.
    scroll_to(&mut u, field_id(0, "originX"));
    type_into(&mut u, "Origin X", "0", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.origin, t.depth, t.rotation), ([0.0, 50.0], 100.0, [0.0, 0.0, 45.0]));

    // Backface: checked shows the back face; unchecking hides it and keeps the fields.
    scroll_to(&mut u, field_id(0, "originY"));
    let at = checkbox(&mut u, "Show back face");
    click(&mut u, at);
    let t = transform(&u, r);
    assert!(!t.backface);
    assert_eq!((t.origin, t.depth, t.rotation), ([0.0, 50.0], 100.0, [0.0, 0.0, 45.0]));
}
