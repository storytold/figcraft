//! The clipboard HTML a copy writes for design apps (#1917): the metadata and canvas spans Figma
//! reads, the hidden helper page that carries instance mains, and the round trip back through
//! FigCraft's own design paste.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use super::{CLIP_CLOSE, CLIP_OPEN, clipboard_design_html, design_clipboard_buffer, design_clipboard_html, design_clipboard_metadata};
use crate::Session;
use crate::params::id_of;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id(s: &mut Session, cmd: &str, p: Value) -> NodeId {
    id_of(&run(s, cmd, p)["id"]).unwrap()
}

fn ids(v: &Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().map(|x| id_of(x).unwrap()).collect()
}

#[test]
fn copy_builds_native_figma_html_that_pastes_back_its_layers() {
    let mut s = Session::new();
    let frame = id(&mut s, "frame.create", json!({"x": 40, "y": 60, "width": 220, "height": 120, "name": "Card"}));
    let _badge = id(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 20, "parent": frame, "name": "Badge"}));
    let _label = id(&mut s, "node.create", json!({"type": "text", "x": 10, "y": 50, "parent": frame, "name": "Label", "text": "Hello world"}));
    run(&mut s, "edit.copy", json!({"ids": [frame]}));

    let html = clipboard_design_html(&s).expect("a copy mirrors native design HTML");
    assert!(html.contains("data-metadata=\"<!--(figmeta)"), "{html:.200}");
    assert!(html.contains("(/figmeta)-->"), "metadata span closes");
    assert!(html.contains(CLIP_OPEN) && html.contains(CLIP_CLOSE), "canvas span present");
    assert!(html.contains("<p>Hello world</p>"), "the plain-text mirror rides along: {html:.200}");
    let meta = design_clipboard_metadata(&html).expect("metadata parses");
    assert!(meta.file.starts_with("figcraft"), "{}", meta.file);
    assert_eq!(meta.file.len(), 24);
    assert!(meta.images.is_empty());
    assert!(meta.selected_nodes.is_empty());
    let canvas = design_clipboard_buffer(&html).expect("the canvas is readable");
    assert!(canvas.starts_with(b"fig-kiwi"), "starts with the .fig canvas header");

    // Paste the HTML the way paste from another design app does: the copied layers come back whole.
    let mut p = Session::new();
    let out = run(&mut p, "edit.pasteDesignLayers", json!({"html": html}));
    assert!(out.get("warnings").is_none(), "no paste warnings: {out}");
    let pasted = ids(&out);
    assert_eq!(pasted.len(), 1);
    let doc = p.doc().unwrap();
    let card = doc.node(pasted[0]).unwrap();
    assert_eq!(card.name, "Card");
    assert_eq!((card.width, card.height), (220.0, 120.0));
    let children: Vec<&str> = card.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(children, ["Badge", "Label"]);
    let label = doc.node(card.children[1]).unwrap();
    assert_eq!(label.kind.text().expect("text layer").characters, "Hello world");
    let b = doc.world_bounds(pasted[0]).unwrap();
    assert_eq!((b.x0, b.y0), (40.0, 60.0), "the copy keeps its place");
}

#[test]
fn clipboard_html_puts_instance_mains_on_a_hidden_helper_page() {
    let mut s = Session::new();
    let tile = id(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 120, "height": 60, "name": "Tile"}));
    let _dot = id(&mut s, "shape.rectangle", json!({"x": 12, "y": 12, "width": 20, "height": 20, "parent": tile, "name": "Dot"}));
    let main = id(&mut s, "component.create", json!({"ids": [tile]}));
    let inst = id(&mut s, "instance.create", json!({"component": main, "x": 300, "y": 120}));
    run(&mut s, "edit.copy", json!({"ids": [inst]}));

    let html = clipboard_design_html(&s).expect("design HTML for an instance copy");
    let canvas = design_clipboard_buffer(&html).expect("the canvas is readable");
    let (doc, _) = figcraft_format::fig::try_import_pasted(&canvas, "Clipboard").expect("a canvas").expect("imports");
    // The helper main is not a pasted layer: the first page holds only the copied instance, whose
    // main sits in the library store (the hidden internal-only page resolved it).
    let page = doc.first_page().unwrap();
    let tops = doc.node(page).unwrap().children.clone();
    assert_eq!(tops.len(), 1, "only the copied instance is pasted");
    let copy = doc.node(tops[0]).unwrap();
    let NodeKind::Instance { component, .. } = &copy.kind else { panic!("the pasted layer is not an instance: {:?}", copy.kind) };
    let main_node = doc.node(*component).expect("its main came along");
    assert_eq!(main_node.name, "Tile");
    assert!(matches!(main_node.kind, NodeKind::Component { .. }));
    assert!(doc.is_remote(*component), "the internal-only main lands in the library store");
    assert_ne!(main_node.parent, Some(page));
    let inner: Vec<&str> = main_node.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(inner, ["Dot"]);

    // And FigCraft's own design paste keeps it an instance rather than pasting the main as a layer.
    let mut p = Session::new();
    let out = run(&mut p, "edit.pasteDesignLayers", json!({"html": html}));
    let pasted = ids(&out);
    assert_eq!(pasted.len(), 1);
    let pd = p.doc().unwrap();
    assert!(matches!(pd.node(pasted[0]).unwrap().kind, NodeKind::Instance { .. }), "{:?}", pd.node(pasted[0]).unwrap().kind);
    assert_eq!(pd.node(pd.first_page().unwrap()).unwrap().children.len(), 1);
}

#[test]
fn design_clipboard_html_escapes_the_alt_text_and_refuses_an_empty_copy() {
    let mut s = Session::new();
    assert_eq!(clipboard_design_html(&s), None, "nothing copied: no HTML");
    let shape = id(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Box"}));
    let doc = s.doc().unwrap();
    assert_eq!(design_clipboard_html(doc, &[], "text"), None, "no layers: no canvas");
    let html = design_clipboard_html(doc, &[shape], "a < b & \"c\"").expect("a canvas for the layer");
    assert!(html.contains("<p>a &lt; b &amp; \"c\"</p>"), "{html:.200}");
    assert!(design_clipboard_buffer(&html).is_some());
    assert!(design_clipboard_metadata(&html).is_some_and(|m| m.file.starts_with("figcraft")));
    // The metadata and canvas spans are base64 inside HTML comments, not raw canvas bytes.
    assert!(html.contains("data-buffer=\"<!--"));
    assert!(!html.contains("fig-kiwi"));
}
