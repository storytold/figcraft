//! `collab.join` with a link that ends with `&node=<layer id>` (the CLI, MCP and control channel
//! too): the server gets the link without it, and the file opens on that layer, its page, selected
//! and zoomed to; a page's id opens that page; anything else opens the file as usual (#3087).

use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::json;

use crate::Session;
use crate::live::{Access, Event, Role};
use crate::live_tests::{info, push, serve_as, session};

const LINK: &str = "figcraft://join?host=a:1&file=f&token=t";

/// A file whose second page has a small layer far from the origin: (file, second page, layer).
fn shared() -> (Document, NodeId, NodeId) {
    let mut doc = Document::new("Shared");
    let page = doc.add_page("Second");
    let layer = doc.create(page, NodeKind::Rectangle, "Card", 5000.0, 4000.0, 40.0, 30.0).unwrap();
    (doc, page, layer)
}

/// Join with `link` until the file is in its tab: what the server was asked for.
fn join(s: &mut Session, script: &std::sync::Arc<std::sync::Mutex<crate::live_tests::Script>>, doc: &Document, link: &str) -> String {
    s.execute("collab.join", &json!({"link": link})).unwrap();
    let (_server, id, welcome) = serve_as(doc, Access::Edit);
    push(script, vec![Event::Welcome { info: info(Role::Guest, id), peers: vec![] }, welcome]);
    s.live_poll();
    assert!(s.live().syncing());
    script.lock().unwrap().joined.last().cloned().unwrap()
}

#[test]
fn a_link_with_a_layer_opens_on_it() {
    let (doc, page, layer) = shared();
    for node in [layer.0.to_string(), format!("0:{}", layer.0), format!("figcraft://node/{}", layer.0)] {
        let (mut s, script) = session();
        let asked = join(&mut s, &script, &doc, &format!("{LINK}&node={node}"));
        assert_eq!(asked, LINK, "the server never sees `&node=`");
        let ds = s.ds().unwrap();
        assert_eq!(ds.page, page, "on the layer's page (`{node}`)");
        assert_eq!(ds.selection, vec![layer]);
        let bounds = ds.doc.world_bounds(layer).unwrap();
        assert!(bounds.contains(figcraft_geom::Point::new(ds.view.cx, ds.view.cy)), "zoomed to it");
        assert!(ds.view.zoom > 1.0, "a small layer is zoomed in on");
        assert!(ds.fit_selection_when_sized, "the canvas fits it, not the page, when it gets its size");
    }
}

#[test]
fn a_link_with_a_page_opens_on_that_page() {
    let (doc, page, layer) = shared();
    let (mut s, script) = session();
    join(&mut s, &script, &doc, &format!("{LINK}&node={}", page.0));
    let ds = s.ds().unwrap();
    assert_eq!(ds.page, page);
    assert!(ds.selection.is_empty(), "the page isn't selected as a layer");
    assert!(!ds.fit_selection_when_sized);
    let bounds = ds.doc.world_bounds(layer).unwrap();
    assert!(bounds.contains(figcraft_geom::Point::new(ds.view.cx, ds.view.cy)), "the view fits the page's content");
}

#[test]
fn a_node_parameter_before_others_stays_in_the_link() {
    let (doc, _, layer) = shared();
    let link = format!("figcraft://join?host=a:1&node={}&file=f&token=t", layer.0);
    let (mut s, script) = session();
    let asked = join(&mut s, &script, &doc, &link);
    assert_eq!(asked, link, "the server gets the whole link, as before");
    let ds = s.ds().unwrap();
    assert_eq!(ds.page, doc.first_page().unwrap(), "the file opens as usual");
    assert!(ds.selection.is_empty());
}

#[test]
fn a_link_with_a_divider_opens_the_file_as_usual() {
    let (mut doc, _, _) = shared();
    let divider = doc.add_page("---");
    assert!(doc.is_divider(divider));
    let (mut s, script) = session();
    join(&mut s, &script, &doc, &format!("{LINK}&node={}", divider.0));
    let ds = s.ds().unwrap();
    assert_eq!(ds.page, doc.first_page().unwrap(), "a divider isn't a page to open");
    assert!(ds.selection.is_empty());
}

#[test]
fn a_layer_that_isnt_there_opens_the_file_as_usual() {
    let (doc, _, _) = shared();
    for node in ["999999", "abc", ""] {
        let (mut s, script) = session();
        let asked = join(&mut s, &script, &doc, &format!("{LINK}&node={node}"));
        assert_eq!(asked, LINK);
        let ds = s.ds().unwrap();
        assert_eq!(ds.page, doc.first_page().unwrap(), "`&node={node}`");
        assert!(ds.selection.is_empty());
        assert!(!ds.fit_selection_when_sized);
    }
}
