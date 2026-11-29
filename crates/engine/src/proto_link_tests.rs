//! Prototype links (#2508): `proto.link` names a frame of the prototype, and `proto.present {link}`
//! starts there.

use serde_json::json;

use crate::Session;
use crate::cmd::proto::parse_present_link;
use crate::components::tests::{ex, idv};

#[test]
fn a_prototype_link_presents_from_its_frame() {
    let mut s = Session::new();
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100})));
    let inside = idv(&ex(&mut s, "shape.rectangle", json!({"x": 210, "y": 10, "width": 20, "height": 20, "parent": b})));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let v = ex(&mut s, "proto.link", json!({"start": inside}));
    assert_eq!(v["start"], json!(b), "a layer's link starts at its frame");
    let link = v["link"].as_str().unwrap().to_string();
    assert_eq!(ex(&mut s, "proto.present", json!({"link": link}))["start"], json!(b), "not at the selected frame");
    assert_eq!(ex(&mut s, "proto.link", json!({}))["start"], json!(a), "without a start, the selected frame");
    for bad in ["figcraft://present/+5", "figcraft://present/", "figcraft://comment/5", "5", "figcraft://present/987654"] {
        assert!(s.execute("proto.present", &json!({"link": bad})).is_err(), "{bad}");
    }
    assert_eq!(parse_present_link(&format!("{link}/")), parse_present_link(&link), "a trailing slash is the same link");
}
