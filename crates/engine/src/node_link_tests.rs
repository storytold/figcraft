//! A layer's link (what Copy link to selection copies, `figcraft://node/<id>`) names that layer
//! wherever a command takes a layer id, so an agent can be handed the link as it was copied (#2295).

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn rect(s: &mut Session, x: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10}))["id"]).unwrap()
}

#[test]
fn a_copied_link_targets_its_layer_in_commands() {
    let mut s = Session::new();
    let (a, b) = (rect(&mut s, 0.0), rect(&mut s, 20.0));
    ex(&mut s, "select.set", json!({"ids": [b.link()]}));
    assert_eq!(s.selection(), [b]);
    ex(&mut s, "object.rename", json!({"ids": [a.link()], "name": "Linked"}));
    assert_eq!(s.doc().unwrap().node(a).unwrap().name, "Linked");
    assert_ne!(s.doc().unwrap().node(b).unwrap().name, "Linked", "only the linked layer");
    // A page's link (what Cmd/Ctrl+L copies with nothing selected) goes to that page.
    let second = id_of(&ex(&mut s, "page.add", json!({}))["id"]).unwrap();
    let first = s.doc().unwrap().pages[0];
    ex(&mut s, "page.select", json!({"id": first.link()}));
    assert_eq!(s.page().unwrap(), first);
    assert_ne!(first, second);
}

#[test]
fn a_link_reads_back_as_its_id_and_a_broken_one_is_refused() {
    for id in [NodeId(0), NodeId(7), NodeId(u64::MAX)] {
        assert_eq!(id_of(&json!(id.link())), Some(id), "{}", id.link());
    }
    for broken in ["figcraft://node/", "figcraft://node/x", "figcraft://node/+3", "figcraft://comment/3"] {
        assert_eq!(id_of(&json!(broken)), None, "{broken}");
    }
}
