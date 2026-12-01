//! Shift-click and Cmd/Ctrl+Shift-click add layers at any depth to the selection (#2830).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn frame(s: &mut Session, x: f64, y: f64, size: f64, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": size, "height": size});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id_of(&ex(s, "frame.create", p)["id"]).unwrap()
}

/// The middle of `id` on the page.
fn centre(s: &Session, id: NodeId) -> (f64, f64) {
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    (b.center().x, b.center().y)
}

fn click(s: &mut Session, at: (f64, f64), shift: bool, cmd: bool) {
    for kind in [PointerKind::Down, PointerKind::Up] {
        let mut e = PointerEvent::at(kind, at.0, at.1, 1.0);
        (e.shift, e.cmd) = (shift, cmd);
        s.pointer(&e).unwrap();
    }
}

fn sorted(mut v: Vec<NodeId>) -> Vec<NodeId> {
    v.sort();
    v
}

/// Frame `a` holding `a1` (two levels down), and frame `b` holding `b1` holding `b2` and `b3`
/// (three levels down), side by side.
struct Cards {
    a1: NodeId,
    b1: NodeId,
    b2: NodeId,
    b3: NodeId,
}

fn cards(s: &mut Session) -> Cards {
    let a = frame(s, 0.0, 0.0, 200.0, None);
    let a1 = frame(s, 20.0, 20.0, 100.0, Some(a));
    let b = frame(s, 400.0, 0.0, 300.0, None);
    let b1 = frame(s, 20.0, 20.0, 260.0, Some(b));
    let b2 = frame(s, 20.0, 20.0, 80.0, Some(b1));
    let b3 = frame(s, 140.0, 140.0, 80.0, Some(b1));
    ex(s, "select.none", json!({}));
    Cards { a1, b1, b2, b3 }
}

/// Selection before, point, Shift, Cmd/Ctrl, selection after, derivation.
type Row = (Vec<NodeId>, (f64, f64), bool, bool, Vec<NodeId>, &'static str);

#[test]
fn shift_click_adds_a_layer_at_another_depth() {
    let mut s = Session::new();
    let k = cards(&mut s);
    let (on_b2, on_b3) = (centre(&s, k.b2), centre(&s, k.b3));
    let rows: Vec<Row> = vec![
        (vec![k.a1], on_b2, true, false, vec![k.a1, k.b1], "Shift adds what a plain click there picks"),
        (vec![k.a1], on_b2, true, true, vec![k.a1, k.b2], "Cmd/Ctrl+Shift adds the deepest layer there"),
        (vec![k.a1, k.b2], on_b3, true, false, vec![k.a1, k.b2, k.b3], "next to a selected layer, Shift adds at its level"),
        (vec![k.a1, k.b2], on_b2, true, false, vec![k.a1], "Shift on a selected layer takes it out"),
        (vec![k.a1, k.b2], on_b2, true, true, vec![k.a1], "so does Cmd/Ctrl+Shift"),
    ];
    for (before, at, shift, cmd, after, why) in rows {
        ex(&mut s, "select.set", json!({"ids": before}));
        click(&mut s, at, shift, cmd);
        assert_eq!(sorted(s.selection()), sorted(after), "{why}");
    }
}
