//! Deleting the open page, or turning it into a divider, opens the page next to it, skipping
//! dividers: the first after it, else the last before it (#3022).

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn add(s: &mut Session, name: &str) -> NodeId {
    NodeId(ex(s, "page.add", json!({"name": name}))["id"].as_u64().unwrap())
}

#[test]
fn the_open_page_gives_way_to_its_neighbour_past_dividers() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let doomed = add(&mut s, "Doomed");
    let divider = add(&mut s, "-");
    let after = add(&mut s, "After");
    let last = add(&mut s, "Last");
    assert_eq!(s.doc().unwrap().pages, [first, doomed, divider, after, last]);

    ex(&mut s, "page.select", json!({"id": doomed}));
    ex(&mut s, "page.delete", json!({"id": doomed}));
    assert_eq!(s.page().unwrap(), after, "the next page past the divider opens, not the first");

    ex(&mut s, "page.select", json!({"id": last}));
    ex(&mut s, "page.delete", json!({"id": last}));
    assert_eq!(s.page().unwrap(), after, "with no page after it, the one before it opens");

    ex(&mut s, "page.rename", json!({"id": after, "name": "-"}));
    assert!(s.doc().unwrap().is_divider(after));
    assert_eq!(s.page().unwrap(), first, "turned into a divider, it gives way to the last page before it that isn't one");
}
