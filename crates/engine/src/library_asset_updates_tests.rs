//! Library updates accepted one asset at a time: `library.acceptUpdates {assets}` pulls in only the
//! assets named, the rest stay offered, and `library.updates {page}` lists only what the current
//! page uses.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

fn fill(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default()
}

/// The names of the components `library.updates` offers.
fn offered(s: &mut Session, p: Value) -> Vec<String> {
    let u = ex(s, "library.updates", p);
    u["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l["components"].as_array().cloned().unwrap_or_default())
        .map(|c| c["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The asset id `library.updates` gives component `name`.
fn asset(s: &mut Session, name: &str) -> Value {
    let u = ex(s, "library.updates", json!({}));
    let rows = u["libraries"][0]["components"].as_array().cloned().unwrap_or_default();
    rows.into_iter().find(|c| c["name"] == name).map(|c| c["id"].clone()).unwrap()
}

#[test]
fn accepting_one_updated_component_leaves_the_other_offered() {
    let d = std::env::temp_dir().join(format!("figcraft-asset-updates-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("kit.figcraft").to_string_lossy().into_owned();
    // A library with two components, Chip and Tag, both red.
    let mut lib = Session::new();
    let mut mains = Vec::new();
    for (k, name) in ["Chip", "Tag"].into_iter().enumerate() {
        let f = id_of(&ex(&mut lib, "frame.create", json!({"x": k * 100, "y": 0, "width": 40, "height": 20, "name": name}))["id"]).unwrap();
        ex(&mut lib, "node.set", json!({"id": f, "props": {"fill": "#ff0000"}}));
        mains.push(id_of(&ex(&mut lib, "component.create", json!({"ids": [f]}))["id"]).unwrap());
    }
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    // A file using Chip on its first page and Tag on a second.
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let chip = id_of(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0}))["id"]).unwrap();
    ex(&mut s, "page.add", json!({"name": "Tags"}));
    let tag = id_of(&ex(&mut s, "library.place", json!({"library": lid, "component": "Tag", "x": 0, "y": 0}))["id"]).unwrap();
    // Both turn green in a new version.
    for m in &mains {
        ex(&mut lib, "node.set", json!({"id": m, "props": {"fill": "#00ff00"}}));
    }
    ex(&mut lib, "library.publish", json!({}));
    ex(&mut lib, "file.save", json!({}));

    let mut both = offered(&mut s, json!({}));
    both.sort();
    assert_eq!(both, ["Chip", "Tag"]);
    assert_eq!(offered(&mut s, json!({"page": true})), ["Tag"], "the page with the Tag uses only the Tag");
    let u = ex(&mut s, "library.updates", json!({}));
    let row = &u["libraries"][0]["components"][0];
    assert!(row["newVersion"].as_u64() > row["version"].as_u64(), "each row has its version here and the library's: {row}");

    // Something nothing offers is refused, and changes nothing.
    assert!(s.execute("library.acceptUpdates", &json!({"assets": ["no-such-asset"]})).is_err());
    assert_eq!(offered(&mut s, json!({})).len(), 2);

    let tag_asset = asset(&mut s, "Tag");
    let r = ex(&mut s, "library.acceptUpdates", json!({"assets": [tag_asset]}));
    assert_eq!(r["components"], 1);
    assert_eq!(fill(&s, tag), "00FF00", "the accepted component's instances update");
    assert_eq!(fill(&s, chip), "FF0000", "the other's don't");
    assert_eq!(offered(&mut s, json!({})), ["Chip"], "the other stays offered");
    let seen = |s: &Session| s.doc().unwrap().libraries.link(&lid).map(|l| l.version);
    assert_eq!(seen(&s), Some(1), "the library's new version isn't taken while some of it is pending");

    // Undo puts the Tag back on offer; the Chip by its id as a string works the same.
    s.undo().unwrap();
    assert_eq!(fill(&s, tag), "FF0000");
    assert_eq!(offered(&mut s, json!({})).len(), 2);
    let chip_asset = asset(&mut s, "Chip").as_u64().unwrap().to_string();
    ex(&mut s, "library.acceptUpdates", json!({"assets": chip_asset}));
    assert_eq!((fill(&s, chip), fill(&s, tag)), ("00FF00".to_string(), "FF0000".to_string()));
    let tag_asset = asset(&mut s, "Tag");
    ex(&mut s, "library.acceptUpdates", json!({"ids": [lid], "assets": [tag_asset]}));
    assert!(offered(&mut s, json!({})).is_empty());
    assert_eq!(seen(&s), Some(2), "nothing pending: the version is taken");
    let _ = std::fs::remove_dir_all(&d);
}
