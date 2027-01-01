use crate::common::Client;
use serde_json::json;

#[test]
fn cross_page_interactions_are_editable_from_either_page() {
    let mut c = Client::new();
    let source = c.create(json!({"type":"frame", "name":"Materials"}));
    let local = c.create(json!({"type":"frame", "name":"List"}));
    c.run("page.add", json!({"name":"Locations"}));
    let remote = c.create(json!({"type":"frame", "name":"List"}));
    let index = c.run("proto.interaction.add", json!({"id":source,"dest":remote}))["index"].clone();
    assert_eq!(c.node(&source)["interactions"][0]["actions"][0]["dest"], remote);
    c.run("page.select", json!({"index":0}));
    c.run("proto.action.set", json!({"id":source,"index":index,"path":[0],"action":{"type":"navigate","dest":local}}));
    assert_eq!(c.node(&source)["interactions"][0]["actions"][0]["dest"], local);
    c.run("proto.interaction.set", json!({"id":source,"index":index,"action":{"type":"navigate","dest":remote}}));
    assert_eq!(c.node(&source)["interactions"][0]["actions"][0]["dest"], remote);
    c.run("proto.interaction.remove", json!({"id":source,"index":index}));
    assert!(c.node(&source).get("interactions").is_none());
}
