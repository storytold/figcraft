//! Per-layer generation tokens (`NodeGuid`, #3604): made with the layer, remade for a copy,
//! kept when undo brings the same layer back.

use super::*;
use serde_json::Value;

fn guid_of(d: &Document, id: NodeId) -> NodeGuid {
    d.node(id).unwrap().guid
}

#[test]
fn every_new_layer_gets_a_token_and_no_two_share_one() {
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    assert!(!guid_of(&d, p).is_zero(), "the page is a layer too");
    let a = d.create(p, NodeKind::Frame, "A", 0.0, 0.0, 10.0, 10.0).unwrap();
    let b = d.create(p, NodeKind::Rectangle, "B", 0.0, 0.0, 10.0, 10.0).unwrap();
    assert!(!guid_of(&d, a).is_zero());
    assert_ne!(guid_of(&d, a), guid_of(&d, b));
    let made = Node::new(NodeId(99), NodeKind::Rectangle, "Made", 1.0, 1.0);
    assert!(!made.guid.is_zero());
    assert_ne!(made.guid, guid_of(&d, a));
    assert_ne!(NodeGuid::fresh(), NodeGuid::fresh());
}

#[test]
fn a_copy_gets_a_new_token_not_the_originals() {
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
    let r = d.create(f, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    let copy = d.duplicate_into(f, p, None).unwrap();
    assert_ne!(guid_of(&d, copy), guid_of(&d, f));
    let copied_child = d.node(copy).unwrap().children[0];
    assert_ne!(guid_of(&d, copied_child), guid_of(&d, r));
    assert!(!guid_of(&d, copied_child).is_zero());
}

#[test]
fn preserving_paste_keeps_mapped_tokens_and_mints_the_rest() {
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 10.0, 10.0).unwrap();
    let r = d.create(f, NodeKind::Rectangle, "R", 0.0, 0.0, 5.0, 5.0).unwrap();
    let nodes: Vec<Node> = d.subtree(f).iter().filter_map(|i| d.node(*i).cloned()).collect();
    let fresh_map = |d: &mut Document| nodes.iter().map(|n| (n.id, d.alloc_id())).collect::<std::collections::BTreeMap<_, _>>();

    // The in-place refresh path (a library update rewriting layers under the same ids): a mapped
    // source layer's copy carries the mapped token (the local copy's old token, which need not
    // be the source's), a mapped zero stays zero, and an unmapped copy mints fresh.
    let (frame_token, _zero) = (NodeGuid::fresh(), NodeGuid::ZERO);
    let tokens = std::collections::BTreeMap::from([(f, frame_token), (r, NodeGuid::ZERO)]);
    let map = fresh_map(&mut d);
    let kept = d.paste_nodes_preserving_guids(&nodes, &map, f, p, None, &tokens).unwrap();
    assert_ne!(kept, f);
    assert_eq!(guid_of(&d, kept), frame_token, "the mapped token, not the source layer's");
    assert_ne!(frame_token, guid_of(&d, f));
    let kept_child = d.node(kept).unwrap().children[0];
    assert_eq!(guid_of(&d, kept_child), NodeGuid::ZERO, "a mapped zero is pinned, not reminted");

    // Only the frame mapped: the child is a new layer here and mints a fresh token.
    let tokens = std::collections::BTreeMap::from([(f, frame_token)]);
    let map = fresh_map(&mut d);
    let partial = d.paste_nodes_preserving_guids(&nodes, &map, f, p, None, &tokens).unwrap();
    let partial_child = d.node(partial).unwrap().children[0];
    assert_ne!(guid_of(&d, partial_child), guid_of(&d, r));
    assert!(!guid_of(&d, partial_child).is_zero());

    // An ordinary copy is a new layer all the same: new token.
    let map = fresh_map(&mut d);
    let renewed = d.paste_nodes(&nodes, &map, f, p, None).unwrap();
    assert_ne!(guid_of(&d, renewed), guid_of(&d, f));
}

#[test]
fn undoing_a_creation_and_making_a_layer_again_reuses_the_id_not_the_token() {
    // The ABA case (#3604): restoring the snapshot taken before a layer was made rewinds the
    // document's id counter, so the next layer made takes the same id. Its token must differ,
    // or a reader holding (id, old token) would take it for the layer it meant.
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    let before = d.clone();
    let a = d.create(p, NodeKind::Frame, "A", 0.0, 0.0, 10.0, 10.0).unwrap();
    let token_a = guid_of(&d, a);
    d = before;
    let b = d.create(p, NodeKind::Frame, "A", 0.0, 0.0, 10.0, 10.0).unwrap();
    assert_eq!(a, b, "the id really is reused after the undo");
    assert_ne!(token_a, guid_of(&d, b));
}

#[test]
fn undoing_a_deletion_brings_the_same_layer_and_token_back() {
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    let a = d.create(p, NodeKind::Frame, "A", 0.0, 0.0, 10.0, 10.0).unwrap();
    let token = guid_of(&d, a);
    let with_a = d.clone();
    d.remove(a).unwrap();
    assert!(d.node(a).is_none());
    d = with_a;
    assert_eq!(guid_of(&d, a), token);
}

#[test]
fn a_layer_from_a_file_without_tokens_reads_as_none_and_copies_get_one() {
    let mut d = Document::new("x");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    // The JSON a file from before tokens existed holds for this layer: no `guid` key.
    let mut json = serde_json::to_value(d.node(r).unwrap()).unwrap();
    assert!(json.get("guid").is_some_and(Value::is_string), "a current layer writes its token: {json}");
    json.as_object_mut().unwrap().remove("guid");
    let legacy: Node = serde_json::from_value(json).unwrap();
    assert_eq!(legacy.guid, NodeGuid::ZERO);
    // And a tokenless layer writes none back, so old files stay tokenless on a plain resave.
    let written = serde_json::to_value(&legacy).unwrap();
    assert!(written.get("guid").is_none(), "{written}");
    // Copying it (the way paste does) mints a real token for the copy.
    d.get_mut(r).unwrap().guid = NodeGuid::ZERO;
    let copy = d.duplicate_into(r, p, None).unwrap();
    assert!(!guid_of(&d, copy).is_zero());
}

#[test]
fn the_seed_mixes_runtime_randomness_and_clock() {
    // The combiner is pure and deterministic...
    let a = mix_seed(Some([1; 8]), 42);
    assert_eq!(a, mix_seed(Some([1; 8]), 42));
    // ...but every input changes the seed: another runtime's random bytes, no random source at
    // all, or another clock reading each give a different stream.
    assert_ne!(a, mix_seed(Some([2; 8]), 42));
    assert_ne!(a, mix_seed(None, 42));
    assert_ne!(a, mix_seed(Some([1; 8]), 43));
}

#[test]
fn seed_material_reads_the_runtime_clock() {
    // The material a runtime actually seeds from is not a constant: a later reading differs, so
    // two tabs/processes starting at different moments don't mint the same token sequence.
    let a = seed_material();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_ne!(a, seed_material());
}

#[test]
fn a_token_round_trips_through_json_as_hex_text() {
    let g = NodeGuid::fresh();
    assert_eq!(g.to_string().len(), 32);
    let v = serde_json::to_value(g).unwrap();
    assert_eq!(v, Value::String(g.to_string()));
    assert_eq!(serde_json::from_value::<NodeGuid>(v).unwrap(), g);
    assert_eq!(serde_json::from_value::<NodeGuid>(Value::String(String::new())).unwrap(), NodeGuid::ZERO);
}
