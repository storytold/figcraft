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

/// What the layers of `doc` take: each look, text and vector once, however many layers share it.
fn memory(doc: &figcraft_doc::Document) -> usize {
    use std::mem::size_of_val;
    let paints = |list: &[figcraft_doc::color::Paint]| size_of_val(list);
    let mut parts = std::collections::BTreeMap::new();
    for n in doc.nodes() {
        parts.insert(std::sync::Arc::as_ptr(n.look.as_arc()) as usize, size_of_val(&*n.look) + paints(&n.fills) + paints(&n.strokes));
        match &n.kind {
            NodeKind::Text(t) => parts.insert(std::sync::Arc::as_ptr(t.as_arc()) as usize, t.characters.len()),
            NodeKind::Vector { network } => {
                let regions = network.regions.iter().map(|r| paints(r.fills.as_deref().unwrap_or_default())).sum::<usize>();
                parts.insert(std::sync::Arc::as_ptr(network.as_arc()) as usize, size_of_val(&*network.vertices) + regions)
            }
            _ => None,
        };
    }
    doc.nodes().map(size_of_val).sum::<usize>() + parts.values().sum::<usize>()
}

/// Opening gives a layer the colours its variables have, and a text its style's link to each
/// character: copies that shared all of it no longer do, so reading has to count on it.
#[test]
fn opening_a_small_file_takes_no_more_memory_than_reading_allows_it() {
    const LEAST_BUDGET: usize = 16 * 1024 * 1024;
    let fills = vec![r#"{"type":"solid","color":{"r":0,"g":0,"b":0,"a":1}}"#; 1000].join(",");
    let sources = [
        format!(r#""type":"rectangle","bound":{{"fills/0/color":"v"}},"fills":[{fills}]"#),
        format!(
            r#""type":"vector","network":{{"vertices":[],"segments":[],"regions":[
            {{"winding":"nonZero","loops":[],"bound":{{"fills/0/color":"v"}},"fills":[{fills}]}}]}}"#
        ),
        format!(r#""type":"text","styles":{{"text":"s"}},"characters":"{}""#, "x".repeat(100_000)),
    ];
    for source in &sources {
        let file = |copies: usize| {
            let ids: Vec<String> = (3..copies + 3).map(|id| id.to_string()).collect();
            let layers: String = ids.iter().map(|id| format!(r#","{id}":{{"mirror":true,"id":{id},"source":2,"parent":1}}"#)).collect();
            format!(
                r#"{{"format":"figcraft","version":1,"imageIndex":[],"name":"B","pages":[1],"next_id":{},
                "styles":[{{"id":"s","name":"S","type":"text","style":{{}}}}],
                "variables":{{"collections":[{{"id":"c","name":"C","modes":[{{"id":"m","name":"M"}}]}}],"variables":[{{"id":"v","name":"V",
                "collection":"c","resolvedType":"color","values":{{"m":{{"type":"color","value":{{"r":1,"g":0,"b":0,"a":1}}}}}}}}]}},"nodes":{{
                "1":{{"id":1,"name":"Page","type":"page","width":0,"height":0,"children":[2,{}]}},
                "2":{{"id":2,"name":"","parent":1,"width":1,"height":1,{source}}}{layers}}}}}"#,
                copies + 3,
                ids.join(",")
            )
        };
        let what = &source[..30];
        // The most copies a file may have.
        let (doc, budget) = [2000, 1000, 500, 250, 100, 50]
            .into_iter()
            .find_map(|copies| {
                let text = file(copies);
                let (doc, issues) = figcraft_format::from_json(&text).ok()?;
                assert!(issues.is_empty(), "{what}: {issues:?}");
                Some((doc, (256 * text.len()).max(LEAST_BUDGET)))
            })
            .unwrap();
        let read = memory(&doc);
        let opened = memory(&crate::DocState::new(doc, None).doc);
        assert!(opened > 10 * read, "{what}: opening gives the copies their own ({read} to {opened})");
        assert!(opened < budget, "{what}: {opened} of {budget}");
    }
}
