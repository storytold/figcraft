//! The Dash cap, dash offset and dashes on corners through the session: `node.set`, the saved file, inspection and copied properties.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{NodeId, StrokeCap};

/// A 200-long vector with a dashed 10 px black stroke.
fn line(s: &mut Session) -> NodeId {
    let v = id_of(&s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center", "dashes": [20, 20]}}))
        .unwrap();
    v
}

fn set(s: &mut Session, id: NodeId, cap: Value) -> crate::Result<Value> {
    s.execute("node.set", &json!({"id": id, "props": {"dashCap": cap}}))
}

fn cap(s: &Session, id: NodeId) -> Option<StrokeCap> {
    s.doc().unwrap().node(id).unwrap().stroke.dash_cap
}

#[test]
fn node_set_takes_the_three_caps_and_null_clears_it() {
    let mut s = Session::new();
    let l = line(&mut s);
    assert_eq!(cap(&s, l), None, "unset by default");
    for (name, want) in [("round", StrokeCap::Round), ("square", StrokeCap::Square), ("none", StrokeCap::None)] {
        set(&mut s, l, json!(name)).unwrap();
        assert_eq!(cap(&s, l), Some(want));
    }
    for junk in [json!("lineArrow"), json!("triangleArrow"), json!("wobbly"), json!(3)] {
        assert!(set(&mut s, l, junk).is_err());
    }
    assert_eq!(cap(&s, l), Some(StrokeCap::None), "a rejected value changes nothing");
    set(&mut s, l, Value::Null).unwrap();
    assert_eq!(cap(&s, l), None);
}

#[test]
fn it_saves_only_when_set_and_older_files_open_unset() {
    let mut s = Session::new();
    let l = line(&mut s);
    let bytes = |s: &Session| figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let unset = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    assert!(!unset.contains("dash_cap") && !unset.contains("dashCap"), "not written when unset");
    let (open, _) = figcraft_format::load_bytes(&bytes(&s)).unwrap();
    assert_eq!(open.node(l).unwrap().stroke.dash_cap, None);
    set(&mut s, l, json!("round")).unwrap();
    let (open, _) = figcraft_format::load_bytes(&bytes(&s)).unwrap();
    assert_eq!(open.node(l).unwrap().stroke.dash_cap, Some(StrokeCap::Round));
}

#[test]
fn inspect_shows_it_and_copied_properties_carry_it() {
    let mut s = Session::new();
    let (a, b) = (line(&mut s), line(&mut s));
    set(&mut s, a, json!("square")).unwrap();
    assert_eq!(s.execute("node.get", &json!({"id": a})).unwrap()["dashCap"], "square");
    assert!(s.execute("node.get", &json!({"id": b})).unwrap().get("dashCap").is_none(), "only when set");
    s.execute("edit.copyProperties", &json!({"id": a})).unwrap();
    s.execute("edit.pasteProperties", &json!({"ids": [b]})).unwrap();
    assert_eq!(cap(&s, b), Some(StrokeCap::Square));
    // Copying an unset stroke clears what it pastes over.
    set(&mut s, a, Value::Null).unwrap();
    s.execute("edit.copyProperties", &json!({"id": a})).unwrap();
    s.execute("edit.pasteProperties", &json!({"ids": [b]})).unwrap();
    assert_eq!(cap(&s, b), None);
}

#[test]
fn node_set_rejects_bad_dashes_and_keeps_the_stroke() {
    let mut s = Session::new();
    let l = line(&mut s);
    let dashes = |s: &Session| s.doc().unwrap().node(l).unwrap().stroke.dashes.clone();
    for bad in [json!([5, "x", 20]), json!([5, true, 20]), json!([5, false, 20]), json!("abc"), json!(5)] {
        assert!(s.execute("node.set", &json!({"id": l, "props": {"dashes": bad}})).is_err());
        assert_eq!(dashes(&s), vec![20.0, 20.0], "a rejected value changes nothing");
    }
    s.execute("node.set", &json!({"id": l, "props": {"dashes": [5, 20]}})).unwrap();
    assert_eq!(dashes(&s), vec![5.0, 20.0]);
    s.execute("node.set", &json!({"id": l, "props": {"dashes": null}})).unwrap();
    assert!(dashes(&s).is_empty());
}

#[test]
fn dash_offset_and_corners_set_save_inspect_and_copy() {
    let mut s = Session::new();
    let (a, b) = (line(&mut s), line(&mut s));
    let stroke = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().stroke.clone();
    s.execute("node.set", &json!({"id": a, "props": {"dashOffset": 7.5, "dashCorners": true}})).unwrap();
    assert_eq!((stroke(&s, a).dash_offset, stroke(&s, a).dash_corners), (7.5, true));
    for bad in [
        json!({"dashOffset": "x"}),
        json!({"dashOffset": true}),
        json!({"dashOffset": null}),
        json!({"dashCorners": 1}),
        json!({"dashCorners": "yes"}),
    ] {
        assert!(s.execute("node.set", &json!({"id": a, "props": bad})).is_err(), "{bad}");
    }
    assert_eq!((stroke(&s, a).dash_offset, stroke(&s, a).dash_corners), (7.5, true), "a rejected value changes nothing");
    let got = s.execute("node.get", &json!({"id": a})).unwrap();
    assert_eq!((got["dashOffset"].as_f64(), got["dashCorners"].as_bool()), (Some(7.5), Some(true)));
    let plain = s.execute("node.get", &json!({"id": b})).unwrap();
    assert!(plain.get("dashOffset").is_none() && plain.get("dashCorners").is_none(), "only when set");
    let (open, _) = figcraft_format::load_bytes(&figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap()).unwrap();
    assert_eq!((open.node(a).unwrap().stroke.dash_offset, open.node(a).unwrap().stroke.dash_corners), (7.5, true));
    s.execute("edit.copyProperties", &json!({"id": a})).unwrap();
    s.execute("edit.pasteProperties", &json!({"ids": [b]})).unwrap();
    assert_eq!((stroke(&s, b).dash_offset, stroke(&s, b).dash_corners), (7.5, true));
    s.execute("node.set", &json!({"id": a, "props": {"dashOffset": 0, "dashCorners": false}})).unwrap();
    // Scaling keeps the dashes where they were along the stroke: the offset scales with them.
    crate::cmd::arrange::scale_node(s.doc_mut().unwrap(), b, 2.0).unwrap();
    assert_eq!((stroke(&s, b).dashes, stroke(&s, b).dash_offset), (vec![40.0, 40.0], 15.0));
    // An offset scaling took far out copies across as it is, so the pasted dashes fall the same.
    for _ in 0..14 {
        crate::cmd::arrange::scale_node(s.doc_mut().unwrap(), b, 2.0).unwrap();
    }
    let far = stroke(&s, b).dash_offset;
    assert!(far > 100_000.0, "{far}");
    let c = line(&mut s);
    s.execute("edit.copyProperties", &json!({"id": b})).unwrap();
    s.execute("edit.pasteProperties", &json!({"ids": [c]})).unwrap();
    assert_eq!(stroke(&s, c).dash_offset, far);
    let fresh = line(&mut s);
    assert_eq!(stroke(&s, a), stroke(&s, fresh), "back to the defaults");
}

/// An instance scaled with the Scale tool still follows its main's stroke when the main's dash
/// offset doesn't come back exactly from scaling there and back: the offset the scale made is no
/// override of its own.
#[test]
fn a_scaled_instance_follows_its_mains_dashed_stroke() {
    for (offset, factor) in [(0.7, 0.3), (0.1, 3.0), (1.3, 0.7), (2.9, 1.1)] {
        let mut s = Session::new();
        let f = id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap()["id"]).unwrap();
        let r = id_of(&s.execute("shape.rectangle", &json!({"parent": f, "x": 5, "y": 5, "width": 30, "height": 30})).unwrap()["id"]).unwrap();
        s.execute("node.set", &json!({"id": r, "props": {"strokes": ["#000000"], "dashes": [3, 2], "dashOffset": offset}})).unwrap();
        let main = id_of(&s.execute("component.create", &json!({"ids": [f]})).unwrap()["id"]).unwrap();
        let inst = id_of(&s.execute("instance.create", &json!({"component": main, "x": 100, "y": 0})).unwrap()["id"]).unwrap();
        s.execute("transform.scale", &json!({"ids": [inst], "factor": factor})).unwrap();
        s.execute("node.set", &json!({"id": r, "props": {"strokeWeight": 3}})).unwrap();
        let d = s.doc().unwrap();
        let layer = d.node(d.node(inst).unwrap().children[0]).unwrap();
        assert!(
            (layer.stroke.weight - 3.0 * factor).abs() < 1e-9,
            "{offset} × {factor}: the new weight at the instance's scale, not {}",
            layer.stroke.weight
        );
        assert!((layer.stroke.dash_offset - offset * factor).abs() < 1e-9, "{offset} × {factor}: {}", layer.stroke.dash_offset);
    }
}
