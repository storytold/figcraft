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

/// In a frame on another variable mode than the main's, a `.fig` file saves the layout an instance's
/// layers have there but leaves the bound sizes and visibility at the main's values. Those take the
/// mode's values when the file opens, and the saved layout stays.
#[test]
fn opened_fig_settles_bound_instance_layers_in_the_mode_of_the_frame_around() {
    let mut s = Session::new();
    let make = |s: &mut Session, cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap()["id"].as_u64().map(figcraft_doc::NodeId).unwrap();
    let card = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 700, "height": 80, "name": "Card"}));
    let image = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 600, "height": 40, "parent": card, "name": "Image"}));
    let rect = |parent, name| json!({"x": 0, "y": 0, "width": 600, "height": 20, "parent": parent, "props": {"name": name}});
    make(&mut s, "shape.rectangle", rect(image, "Photo"));
    let badge = make(&mut s, "shape.rectangle", rect(card, "Badge"));
    let caption = make(&mut s, "shape.rectangle", rect(image, "Caption"));
    let strip = make(&mut s, "frame.create", json!({"x": 0, "y": 40, "width": 600, "height": 20, "parent": card, "name": "Strip"}));
    let bar = make(&mut s, "shape.rectangle", rect(strip, "Bar"));
    let lane = make(&mut s, "frame.create", json!({"x": 0, "y": 60, "width": 700, "height": 20, "parent": card, "name": "Lane"}));
    let floor = make(&mut s, "shape.rectangle", rect(lane, "Floor"));
    let loose = make(&mut s, "shape.rectangle", rect(card, "Loose"));
    let column = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 700, "height": 600, "parent": card, "name": "Column"}));
    let panel = make(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 600, "height": 600, "parent": column, "name": "Panel"}));
    let pin = make(&mut s, "shape.rectangle", json!({"x": 0, "y": 580, "width": 20, "height": 20, "parent": panel, "props": {"name": "Pin"}}));
    s.execute("node.set", &json!({"id": pin, "props": {"constraints": {"horizontal": "left", "vertical": "bottom"}}})).unwrap();
    let wave = make(&mut s, "vector.create", json!({"path": "M0 0 L600 0 L300 20 Z", "parent": card, "props": {"name": "Wave"}}));
    // Hugging their own content: no layout around them gives them a size or a place.
    let rows = [("Bottom row", "bottom"), ("Scaled row", "scale")].map(|(name, vertical)| {
        let row = make(&mut s, "frame.create", json!({"x": 0, "y": 580, "width": 20, "height": 20, "parent": panel, "name": name}));
        make(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": row}));
        s.execute("layout.add", &json!({"ids": [row]})).unwrap();
        let constraints = json!({"horizontal": "left", "vertical": vertical});
        s.execute("node.set", &json!({"id": row, "props": {"sizingV": "hug", "constraints": constraints}})).unwrap();
        row
    });
    for id in [image, strip, lane, column] {
        s.execute("layout.add", &json!({"ids": [id]})).unwrap();
        s.execute("node.set", &json!({"id": id, "props": {"layout": "vertical", "sizingH": "fixed"}})).unwrap();
    }
    for id in [caption, bar] {
        s.execute("node.set", &json!({"id": id, "props": {"sizingH": "fill"}})).unwrap();
    }
    for id in [lane, column] {
        s.execute("node.set", &json!({"id": id, "props": {"padding": 0, "sizingV": "fixed"}})).unwrap();
    }
    s.execute("node.set", &json!({"id": panel, "props": {"sizingV": "fill"}})).unwrap();
    for id in [floor, loose] {
        s.execute("node.set", &json!({"id": id, "props": {"minWidth": 400}})).unwrap();
    }
    let card = make(&mut s, "component.create", json!({"ids": [card]}));
    s.execute("variable.createCollection", &json!({"name": "Screen", "modes": ["Desktop", "Mobile"]})).unwrap();
    for (name, kind, desktop, mobile) in
        [("width", "number", json!(600), json!(300)), ("same", "number", json!(20), json!(20)), ("badge", "boolean", json!(true), json!(false))]
    {
        let values = json!({"Desktop": desktop, "Mobile": mobile});
        s.execute("variable.create", &json!({"collection": "Screen", "name": name, "type": kind, "values": values})).unwrap();
    }
    s.execute("variable.bind", &json!({"ids": [image, strip, wave, floor, loose, panel], "field": "width", "variable": "width"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [caption], "field": "height", "variable": "width"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [bar], "field": "height", "variable": "same"})).unwrap();
    s.execute("variable.bind", &json!({"ids": rows, "field": "width", "variable": "same"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [badge], "field": "visible", "variable": "badge"})).unwrap();
    for (name, y) in [("Desktop", 200), ("Phone", 500)] {
        let frame = make(&mut s, "frame.create", json!({"x": 0, "y": y, "width": 700, "height": 200, "name": name}));
        s.execute("instance.create", &json!({"component": card, "x": 0, "y": 0, "parent": frame})).unwrap();
    }
    let find = |doc: &figcraft_doc::Document, frame: &str, name: &str| {
        let frame = doc.nodes().find(|n| n.name == frame).unwrap().id;
        doc.subtree(frame).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == name).unwrap().clone()
    };
    // As the file has it: the mode is on the frame, the layout of the mode on the layers that
    // aren't bound, and the main's values on the bound ones.
    let mut doc = s.doc().unwrap().clone();
    let screen = doc.variables.collection("Screen").unwrap();
    let (screen, mobile) = (screen.id.clone(), screen.modes[1].id.clone());
    let (phone, photo) = (find(&doc, "Phone", "Phone").id, find(&doc, "Phone", "Photo").id);
    doc.node_mut(phone).unwrap().var_modes.insert(screen, mobile);
    doc.node_mut(photo).unwrap().width = 300.0;
    let column = find(&doc, "Phone", "Column").id;
    doc.node_mut(column).unwrap().height = 300.0;
    for name in ["Pin", "Bottom row", "Scaled row"] {
        let id = find(&doc, "Phone", name).id;
        doc.node_mut(id).unwrap().transform = figcraft_doc::geom::Affine::translate((0.0, 280.0));
    }

    let (bytes, _) = figcraft_format::fig::export(&doc, None).unwrap();
    let doc = crate::cmd::file::load_fig(&bytes, "x").unwrap().unwrap().doc;
    let (wide, narrow) = (find(&doc, "Desktop", "Image"), find(&doc, "Phone", "Image"));
    assert!(narrow.width < wide.width, "{} is not narrower than {}", narrow.width, wide.width);
    assert_eq!(find(&doc, "Phone", "Photo").width, narrow.width, "the saved size fills the image");
    // Its height is bound and its width fills the image: the file has neither for the mode.
    let caption = find(&doc, "Phone", "Caption");
    assert!(caption.height < find(&doc, "Desktop", "Caption").height);
    assert_eq!(caption.width, narrow.width);
    assert_eq!(find(&doc, "Phone", "Bar").width, narrow.width, "also when its height is the same in both modes");
    let (floor, loose) = (find(&doc, "Phone", "Floor"), find(&doc, "Phone", "Loose"));
    assert_eq!((floor.width, floor.child_layout.min_w), (400.0, Some(400.0)), "no narrower than its minimum");
    assert_eq!((loose.width, loose.child_layout.min_w), (300.0, Some(400.0)), "a minimum only counts in auto layout");
    let panel = find(&doc, "Phone", "Panel");
    assert_eq!((panel.width, panel.height), (300.0, 300.0), "its width from the mode, its height from its parent");
    for name in ["Pin", "Bottom row", "Scaled row"] {
        let n = find(&doc, "Phone", name);
        assert_eq!((n.transform.translation().y, n.width, n.height), (280.0, 20.0, 20.0), "{name}: as the file has it in this mode");
    }
    let wave = find(&doc, "Phone", "Wave");
    let NodeKind::Vector { network } = &wave.kind else { panic!("{:?}", wave.kind) };
    let right = network.vertices.iter().map(|v| v.x).fold(0.0, f64::max);
    assert!((right - wave.width).abs() < 0.5, "the outline ends at {right}, its box at {}", wave.width);
    let hidden = find(&doc, "Phone", "Badge");
    assert!(find(&doc, "Desktop", "Badge").visible && !hidden.visible);
    assert!(narrow.overrides.is_empty() && hidden.overrides.is_empty(), "a mode's value is no override");
}
