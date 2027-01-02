//! `.fig` files through the file commands. The importer's own tests (fixtures built in code) are
//! in `figcraft_format::fig`; the local check here runs only when `FIGCRAFT_FIG_SAMPLES` names a
//! folder of `.fig` files with their frames' PNG exports next to them.

use figcraft_doc::{ExportFormat, NodeKind};
use serde_json::json;

use crate::Session;

#[test]
fn damaged_fig_files_fail_cleanly() {
    let dir = std::env::temp_dir().join(format!("figcraft-fig-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("broken.fig");
    std::fs::write(&path, b"fig-kiwi\x65\0\0\0\xff\xff\xff\x7fjunk").unwrap();
    let mut s = Session::new();
    let r = s.execute("file.open", &json!({"path": path.to_string_lossy()}));
    assert!(r.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Local only (`FIGCRAFT_FIG_SAMPLES`): each file opens without warnings, instances link to their
/// mains, and each top frame's 1× PNG export is close to the export saved next to the file.
#[test]
fn local_samples_match_their_exports() {
    let Some(dir) = std::env::var_os("FIGCRAFT_FIG_SAMPLES") else { return };
    let Ok(dir) = std::fs::read_dir(dir) else { return };
    for p in dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "fig")) {
        let mut s = Session::new();
        let r = s.execute("file.open", &json!({"path": p.to_string_lossy()})).unwrap();
        assert_eq!(r["warnings"], json!([]), "{}", p.display());
        let doc = s.doc().unwrap();
        for n in doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })) {
            assert!(n.children.iter().all(|c| doc.node(*c).is_some_and(|c| c.source.is_some())), "{}: {}", p.display(), n.name);
        }
        let page = doc.first_page().unwrap();
        for f in doc.top_frames(page) {
            let name = &doc.node(f).unwrap().name;
            let Ok(want) = image::open(p.with_file_name(format!("{name}.png"))) else { continue };
            let got = crate::cmd::file::export_bytes(doc, &[f], ExportFormat::Png, 1.0).unwrap();
            let (got, want) = (image::load_from_memory(&got).unwrap().to_rgb8(), want.to_rgb8());
            // Exports with effects may be cropped differently; compare the ones of the same size.
            if got.dimensions() != want.dimensions() {
                continue;
            }
            let diff: u64 = got.as_raw().iter().zip(want.as_raw()).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
            let mean = diff as f64 / got.as_raw().len() as f64;
            // Text may use another font where the sample's isn't installed.
            assert!(mean < 4.0, "{name}: mean difference {mean:.2}");
        }
    }
}

/// Layers of an instance copy keep their link to the layer they stand for when the file is
/// opened, also after they were renamed in the copy (a name is no identity), and the override
/// that a rename is stays an override.
#[test]
fn opened_fig_links_instance_layers_by_identity_not_by_name() {
    use base64::Engine as _;
    let mut s = Session::new();
    let make = |s: &mut Session, cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap()["id"].as_u64().map(figcraft_doc::NodeId).unwrap();
    let body = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Inner"}));
    let label = make(&mut s, "text.create", json!({"text": "Label", "x": 2, "y": 2, "parent": body, "props": {"name": "Label"}}));
    let inner = make(&mut s, "component.create", json!({"ids": [body]}));
    let frame = make(&mut s, "frame.create", json!({"x": 100, "y": 0, "width": 200, "height": 60, "name": "Outer"}));
    let outer = make(&mut s, "component.create", json!({"ids": [frame]}));
    let slot = make(&mut s, "instance.create", json!({"component": inner, "x": 0, "y": 0, "parent": outer}));
    s.execute("node.set", &json!({"id": slot, "props": {"name": "Slot"}})).unwrap();
    let copy = make(&mut s, "instance.create", json!({"component": outer, "x": 0, "y": 200}));
    let copy_slot = s.doc().unwrap().node(copy).unwrap().children[0];
    let copy_label = s.doc().unwrap().node(copy_slot).unwrap().children[0];
    s.execute("node.set", &json!({"id": copy_slot, "props": {"name": "Renamed slot"}})).unwrap();
    s.execute("node.set", &json!({"id": copy_label, "props": {"name": "Renamed label"}})).unwrap();
    let _ = label;

    let exported = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    let path = std::env::temp_dir().join(format!("figcraft-slots-{}.fig", std::process::id()));
    std::fs::write(&path, base64::engine::general_purpose::STANDARD.decode(exported["data"].as_str().unwrap()).unwrap()).unwrap();
    let mut opened = Session::new();
    let result = opened.execute("file.open", &json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    result.unwrap();
    let doc = opened.doc().unwrap();
    let outer = doc.nodes().find(|n| n.name == "Outer" && matches!(n.kind, NodeKind::Component { .. })).unwrap();
    let copy = doc.nodes().find(|n| n.name == "Outer" && matches!(n.kind, NodeKind::Instance { .. })).unwrap();
    let slot = doc.node(copy.children[0]).unwrap();
    let label = doc.node(slot.children[0]).unwrap();
    assert_eq!((slot.name.as_str(), label.name.as_str()), ("Renamed slot", "Renamed label"));
    assert_eq!(slot.source, Some(outer.children[0]));
    assert_eq!(label.source, Some(doc.node(outer.children[0]).unwrap().children[0]));
    assert!(slot.overrides.contains("name") && label.overrides.contains("name"));
}

/// An instance resized in Figma keeps its size when an edit to its main rebuilds it, like one resized
/// here, also in proportion or by half a pixel. The others still follow the main: an untouched one, a
/// scaled one, one that hugs its content and one sized by a variable in another mode.
#[test]
fn opened_fig_keeps_the_own_size_of_a_resized_instance() {
    let mut s = Session::new();
    let make = |s: &mut Session, cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap()["id"].as_u64().map(figcraft_doc::NodeId).unwrap();
    let card = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 600, "height": 80, "name": "Card"}));
    make(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 60, "height": 20, "parent": card}));
    let card = make(&mut s, "component.create", json!({"ids": [card]}));
    let tag = make(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 100, "height": 40, "name": "Tag"}));
    make(&mut s, "text.create", json!({"text": "Tag", "x": 0, "y": 0, "parent": tag}));
    s.execute("layout.add", &json!({"ids": [tag]})).unwrap();
    let tag = make(&mut s, "component.create", json!({"ids": [tag]}));
    let strip = make(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 600, "height": 40, "name": "Strip"}));
    let strip = make(&mut s, "component.create", json!({"ids": [strip]}));
    s.execute("variable.createCollection", &json!({"name": "Screen", "modes": ["Desktop", "Mobile"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Screen", "name": "width", "type": "number", "values": {"Desktop": 600, "Mobile": 300}}))
        .unwrap();
    s.execute("variable.bind", &json!({"ids": [strip], "field": "width", "variable": "width"})).unwrap();
    let icon = make(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 24, "height": 24, "name": "Icon"}));
    let dot = make(&mut s, "shape.rectangle", json!({"x": 6, "y": 6, "width": 12, "height": 12, "parent": icon}));
    s.execute("node.set", &json!({"id": dot, "props": {"constraints": {"horizontal": "scale", "vertical": "scale"}}})).unwrap();
    let icon = make(&mut s, "component.create", json!({"ids": [icon]}));
    let phone = make(&mut s, "frame.create", json!({"x": 1000, "y": 900, "width": 700, "height": 200, "name": "Phone"}));
    let holder = make(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 100, "height": 100, "name": "Holder"}));
    for (name, main, parent) in [
        ("Resized", card, None),
        ("Plain", card, None),
        ("Scaled", card, None),
        ("Hugging", tag, None),
        ("In mode", strip, Some(phone)),
        ("Small icon", icon, None),
        ("Nearly", card, None),
        ("Scaled, placed", card, Some(holder)),
    ] {
        let i = make(&mut s, "instance.create", json!({"component": main, "x": 1000, "y": 0, "parent": parent}));
        s.execute("node.set", &json!({"id": i, "props": {"name": name}})).unwrap();
        match name {
            "Resized" => drop(s.execute("node.set", &json!({"id": i, "props": {"width": 300}})).unwrap()),
            "Scaled" => drop(s.execute("transform.scale", &json!({"ids": [i], "factor": 0.5})).unwrap()),
            "Nearly" => drop(s.execute("node.set", &json!({"id": i, "props": {"width": 599.5}})).unwrap()),
            "Scaled, placed" => drop(s.execute("transform.scale", &json!({"ids": [i], "factor": 0.7})).unwrap()),
            "Small icon" => drop(s.execute("node.set", &json!({"id": i, "props": {"width": 16, "height": 16}})).unwrap()),
            "Hugging" => {
                let copy = s.doc().unwrap().node(i).unwrap().children[0];
                s.execute("node.set", &json!({"id": copy, "props": {"characters": "A much longer tag"}})).unwrap();
            }
            _ => {}
        }
    }
    make(&mut s, "component.create", json!({"ids": [holder]}));
    s.execute("variable.setMode", &json!({"ids": [phone], "collection": "Screen", "mode": "Mobile"})).unwrap();

    let (bytes, _) = figcraft_format::fig::export(s.doc().unwrap(), None).unwrap();
    let mut s = Session::with_document(crate::cmd::file::load_fig(&bytes, "x").unwrap().unwrap().doc);
    let node = |s: &Session, name: &str| s.doc().unwrap().nodes().find(|n| n.name == name).unwrap().clone();
    let opened = |s: &Session| ["Resized", "Plain", "Scaled", "Hugging", "In mode", "Small icon", "Nearly"].map(|n| node(s, n).width);
    let before = opened(&s);
    assert_eq!((before[0], before[1], before[2], before[4], before[5], before[6]), (300.0, 600.0, 300.0, 300.0, 16.0, 599.5));
    for name in ["Card", "Tag", "Strip", "Icon"] {
        let main = node(&s, name).id;
        s.execute("node.set", &json!({"id": main, "props": {"clip": false}})).unwrap();
        s.execute("node.set", &json!({"id": main, "props": {"clip": true}})).unwrap();
    }
    assert_eq!(opened(&s), before, "an edit that leaves the main's size alone");
    let card = node(&s, "Card").id;
    s.execute("node.set", &json!({"id": card, "props": {"width": 640}})).unwrap();
    assert_eq!((node(&s, "Resized").width, node(&s, "Plain").width, node(&s, "Scaled").width), (300.0, 640.0, 320.0));
    let icon = node(&s, "Icon").id;
    s.execute("node.set", &json!({"id": icon, "props": {"width": 30}})).unwrap();
    assert_eq!((node(&s, "Small icon").width, node(&s, "Small icon").height), (16.0, 16.0), "resized in proportion, not scaled");
    assert_eq!(node(&s, "Nearly").width, 599.5, "resized by half a pixel");
    let placed = node(&s, "Scaled, placed").width;
    assert!((placed - 448.0).abs() < 1e-3, "0.7 of its main, in a component too: {placed}");
    for name in ["Plain", "Scaled", "Hugging", "In mode"] {
        assert!(!node(&s, name).overrides.contains("size"), "{name}");
    }
    // Scaled, with a layer of other proportions: only the saved scale tells it from a resized one.
    let scaled = node(&s, "Scaled");
    s.execute("node.set", &json!({"id": scaled.children[0], "props": {"width": 90}})).unwrap();
    let mut doc = s.doc().unwrap().clone();
    assert_eq!(scaled.scale_factor, 0.5);
    crate::components::keep_resized(&mut doc, scaled.id);
    assert!(!doc.node(scaled.id).unwrap().overrides.contains("size"));
}
