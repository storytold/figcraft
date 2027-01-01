//! A copy inside an instance shares its look with its main's layer until something in it changes:
//! making or rebuilding an instance writes nothing that is already so.

use super::tests::{card, copy_of, ex, fill, idv};
use super::*;
use crate::Session;
use serde_json::json;

fn shares(s: &Session, a: NodeId, b: NodeId) -> bool {
    let doc = s.doc().unwrap();
    doc.node(a).unwrap().look.ptr_eq(&doc.node(b).unwrap().look)
}

#[test]
fn copies_share_their_mains_look_and_an_override_unshares_only_its_layer() {
    let mut s = Session::new();
    let (main, bg, title, dot) = card(&mut s);
    let made: Vec<NodeId> = (0..2).map(|i| idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 300 * (i + 1), "y": 0})))).collect();
    let all_share = |s: &Session, but: Option<NodeId>| {
        for i in &made {
            for src in [bg, title, dot] {
                let copy = copy_of(s, *i, src);
                assert_eq!(shares(s, copy, src), Some(copy) != but, "copy {copy} of {src}");
            }
        }
    };
    all_share(&s, None);

    // A change of the main rebuilds the copies, which share what it looks like now.
    ex(&mut s, "node.set", json!({"id": dot, "props": {"fill": "#00ff00"}}));
    assert_eq!(fill(&s, copy_of(&s, made[1], dot)), "00FF00");
    all_share(&s, None);

    // An override is its layer's alone, also once the instance is rebuilt.
    let own = copy_of(&s, made[0], bg);
    ex(&mut s, "node.set", json!({"id": own, "props": {"fill": "#0000ff"}}));
    all_share(&s, Some(own));
    ex(&mut s, "node.set", json!({"id": dot, "props": {"opacity": 0.5}}));
    all_share(&s, Some(own));
    assert_eq!((fill(&s, own), fill(&s, bg), fill(&s, copy_of(&s, made[1], bg))), ("0000FF".into(), "EEEEEE".into(), "EEEEEE".into()));

    // Undoing and redoing all of it brings back the same documents.
    let json = |s: &Session| serde_json::to_string(s.doc().unwrap()).unwrap();
    let end = json(&s);
    for _ in 0..3 {
        s.undo().unwrap();
    }
    assert_eq!((fill(&s, own), fill(&s, dot)), ("EEEEEE".into(), "FF0000".into()));
    all_share(&s, None);
    for _ in 0..3 {
        s.redo().unwrap();
    }
    assert_eq!(json(&s), end);

    // Instances rebuilt whole, not just given the change, write nothing that is already so either.
    FULL_REBUILD.with(|f| f.set(true));
    ex(&mut s, "node.set", json!({"id": dot, "props": {"fill": "#ffff00"}}));
    FULL_REBUILD.with(|f| f.set(false));
    assert_eq!(fill(&s, copy_of(&s, made[1], dot)), "FFFF00");
    all_share(&s, Some(own));
    assert!(made.iter().all(|i| shares(&s, *i, main)));
}

#[test]
fn copies_changed_alike_share_their_look_once_the_file_is_opened_again() {
    let mut s = Session::new();
    let (main, bg, ..) = card(&mut s);
    let made: Vec<NodeId> = (0..2).map(|i| idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 300 * (i + 1), "y": 0})))).collect();
    let own: Vec<NodeId> = made.iter().map(|i| copy_of(&s, *i, bg)).collect();
    for id in &own {
        ex(&mut s, "node.set", json!({"id": id, "props": {"fill": "#0000ff"}}));
    }
    assert!(!shares(&s, own[0], own[1]));

    let path = std::env::temp_dir().join(format!("figcraft-shared-looks-{}.figcraft", std::process::id()));
    ex(&mut s, "file.saveAs", json!({"path": path}));
    let mut s = Session::empty();
    ex(&mut s, "file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    assert!(shares(&s, own[0], own[1]) && !shares(&s, own[0], bg));
    let json = |s: &Session| serde_json::to_string(s.doc().unwrap()).unwrap();
    let opened = json(&s);

    // They are still two layers: a change of one leaves the other.
    ex(&mut s, "node.set", json!({"id": own[0], "props": {"fill": "#00ff00"}}));
    assert_eq!((fill(&s, own[0]), fill(&s, own[1]), fill(&s, bg)), ("00FF00".into(), "0000FF".into(), "EEEEEE".into()));
    s.undo().unwrap();
    assert_eq!(json(&s), opened);
}

#[test]
fn a_copy_that_only_equals_its_main_keeps_its_own_look() {
    let mut s = Session::new();
    let (main, bg, ..) = card(&mut s);
    let copy = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 300, "y": 0})));
    let copy = copy_of(&s, copy, bg);
    // Both draw the same half-transparent fill, but only the main's opacity came with its colour: `==`
    // calls them equal, so the copy overrides nothing.
    ex(&mut s, "fill.set", json!({"ids": [bg], "color": "#0000ff80"}));
    let opacity = s.doc().unwrap().node(bg).unwrap().fills[0].opacity;
    ex(&mut s, "fill.set", json!({"ids": [copy], "opacity": opacity}));
    let alphas = |s: &Session| [bg, copy].map(|id| s.doc().unwrap().node(id).unwrap().fills[0].color_alpha);
    let before = alphas(&s);
    let doc = s.doc().unwrap();
    assert!(before[0] != before[1] && doc.node(bg).unwrap().look == doc.node(copy).unwrap().look);

    ex(&mut s, "node.set", json!({"id": bg, "props": {"stroke": "#ff0000", "strokeWeight": 3}}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(copy).unwrap().stroke.weight, 3.0);
    assert!(!shares(&s, copy, bg));
    assert_eq!(alphas(&s), before);
}
