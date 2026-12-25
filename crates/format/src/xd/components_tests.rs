//! XD components, their states and their uses (fixtures built here, from made-up content).

use figcraft_doc::geom::Point;
use figcraft_doc::{Document, Node, NodeKind};
use serde_json::{Value, json};

use super::tests::archive;
use super::{import, import_copying};

fn at(tx: f64, ty: f64) -> Value {
    json!({"a": 1, "b": 0, "c": 0, "d": 1, "tx": tx, "ty": ty})
}

fn rect(name: &str, x: f64, y: f64, w: f64, h: f64, rgb: (u8, u8, u8)) -> Value {
    json!({"type": "shape", "name": name, "transform": at(x, y),
        "style": {"fill": {"type": "solid", "color": {"mode": "RGB", "value": {"r": rgb.0, "g": rgb.1, "b": rgb.2}}}},
        "shape": {"type": "rect", "x": 0, "y": 0, "width": w, "height": h}})
}

fn label(text: &str) -> Value {
    json!({"type": "text", "name": "Label", "transform": at(10.0, 10.0),
        "style": {"font": {"family": "Sans", "style": "Regular", "size": 14}},
        "text": {"frame": {"type": "area", "width": 60, "height": 20}, "rawText": text}})
}

/// A use of component `sid` at `(x, y)` showing `state` (if any) with its own `layers`.
fn use_of(name: &str, sid: &str, x: f64, y: f64, state: Option<&str>, master: bool, layers: Value) -> Value {
    let mut ux = json!({"symbolId": sid});
    if let Some(s) = state {
        ux["stateId"] = json!(s);
    }
    if master {
        ux["isMaster"] = json!(true);
    }
    json!({"type": "syncRef", "name": name, "syncSourceGuid": sid, "transform": at(x, y), "meta": {"ux": ux}, "group": {"children": layers}})
}

/// The "Button" definition: a 80 × 40 background and a label.
fn button_layers(text: &str, rgb: (u8, u8, u8)) -> Value {
    json!([rect("Bg", 0.0, 0.0, 80.0, 40.0, rgb), label(text)])
}

fn button(states: Value) -> Value {
    json!({"type": "syncRef", "name": "Button", "id": "B1", "meta": {"ux": {"symbolId": "B1", "states": states}},
        "group": {"children": button_layers("Go", (0, 0, 255))}})
}

/// One artboard "Home" at (0, 0), 600 × 400, holding `layers`, with `symbols` defined.
fn file(layers: Value, symbols: Value) -> Vec<u8> {
    file_with(layers, json!({"meta": {"ux": {"symbols": symbols}}}))
}

/// [`file`] with the shared `resources` given whole.
fn file_with(layers: Value, resources: Value) -> Vec<u8> {
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-a1", "name": "Home", "uxdesign#bounds": {"x": 0, "y": 0, "width": 600, "height": 400}}
    ]}]});
    let board = json!({"children": [{"type": "artboard", "artboard": {"children": layers}}]});
    archive(&[
        ("manifest", manifest),
        ("artwork/artboard-a1/graphics/graphicContent.agc", board),
        ("resources/graphics/graphicContent.agc", json!({"resources": resources})),
    ])
}

fn all<'d>(doc: &'d Document, name: &str) -> Vec<&'d Node> {
    doc.nodes().filter(|n| n.name == name).collect()
}

fn inside<'d>(doc: &'d Document, root: &Node, name: &str) -> &'d Node {
    doc.subtree(root.id).into_iter().filter_map(|id| doc.node(id)).find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn chars(n: &Node) -> &str {
    match &n.kind {
        NodeKind::Text(t) => &t.characters,
        other => panic!("{other:?}"),
    }
}

/// The instance named `name` and the component it shows.
fn instance<'d>(doc: &'d Document, name: &str) -> (&'d Node, &'d Node) {
    let inst = all(doc, name).into_iter().find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap_or_else(|| panic!("no instance {name}"));
    let NodeKind::Instance { component, .. } = inst.kind else { panic!("not an instance") };
    (inst, doc.node(component).expect("the instance's component is in the document"))
}

fn origin(doc: &Document, n: &Node) -> Point {
    doc.world_transform(n.id) * Point::ORIGIN
}

#[test]
fn the_main_on_the_canvas_is_the_component_and_uses_are_linked_instances() {
    let layers = json!([
        use_of("Button", "B1", 20.0, 30.0, None, true, button_layers("Go", (0, 0, 255))),
        // A use whose label says something else: the override the file records.
        use_of("Buy", "B1", 200.0, 30.0, None, false, button_layers("Buy now", (0, 0, 255))),
    ]);
    let (doc, warnings) = import(&file(layers, json!([button(json!([]))])), "Kit").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(doc.pages.len(), 1, "no components page while the main is on the canvas");
    let (inst, main) = instance(&doc, "Buy");
    assert!(matches!(main.kind, NodeKind::Component { .. }), "{:?}", main.kind);
    assert_eq!(main.name, "Button");
    let home = all(&doc, "Home")[0];
    assert_eq!(main.parent, Some(home.id), "the main stays where it is on the artboard");
    assert_eq!(chars(inside(&doc, inst, "Label")), "Buy now");
    assert_eq!(chars(inside(&doc, main, "Label")), "Go");
    // Both are as large as their layers and start where those do.
    assert!((inst.width - main.width).abs() < 1e-6 && (inst.height - main.height).abs() < 1e-6 && main.width >= 80.0);
    let (m, i) = (origin(&doc, main), origin(&doc, inst));
    assert!((i.x - m.x - 180.0).abs() < 1e-6 && (i.y - m.y).abs() < 1e-6, "{i:?} vs {m:?}");
    assert!((origin(&doc, inside(&doc, inst, "Bg")).x - i.x).abs() < 1e-6, "the layers keep their place in the instance");
}

#[test]
fn states_become_variants_of_a_component_set() {
    let states = json!([
        {"id": "s-default", "name": "Default State", "group": {"children": button_layers("Go", (0, 0, 255))}},
        {"id": "s-hover", "name": "Hover", "group": {"children": button_layers("Go", (255, 0, 0))}},
        {"id": "s-odd", "name": "a=b, c", "group": {"children": []}},
    ]);
    let layers = json!([
        use_of("Plain", "B1", 0.0, 0.0, None, false, button_layers("Go", (0, 0, 255))),
        use_of("Hovered", "B1", 100.0, 0.0, Some("s-hover"), false, button_layers("Go", (255, 0, 0))),
        // No layers of its own: it shows its state's.
        use_of("Bare", "B1", 200.0, 0.0, Some("s-hover"), false, json!([])),
        use_of("Lost", "B1", 300.0, 0.0, Some("s-gone"), false, button_layers("Go", (0, 0, 255))),
    ]);
    let (doc, warnings) = import(&file(layers, json!([button(states)])), "Kit").unwrap();
    // No main on the canvas: the set gets a page of its own.
    assert_eq!(doc.pages.len(), 2);
    let set = doc.nodes().find(|n| matches!(n.kind, NodeKind::ComponentSet { .. })).expect("a component set");
    assert_eq!(set.name, "Button");
    assert_eq!(set.parent, Some(doc.pages[1]));
    assert_eq!(set.children.len(), 3);
    let names: Vec<&str> = set.children.iter().filter_map(|c| doc.node(*c)).map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"State=Default State") && names.contains(&"State=Hover"), "{names:?}");
    assert!(names.iter().all(|n| n.matches('=').count() == 1 && !n.contains(',')), "state names stay one property: {names:?}");
    // The variants sit side by side inside the set, which covers them.
    let (a, b) = (doc.node(set.children[0]).unwrap(), doc.node(set.children[1]).unwrap());
    assert!(origin(&doc, b).x >= origin(&doc, a).x + a.width, "{names:?}");
    assert!(set.width >= a.width + b.width);

    let (_, plain) = instance(&doc, "Plain");
    assert_eq!(plain.name, "State=Default State");
    let (_, hovered) = instance(&doc, "Hovered");
    assert_eq!(hovered.name, "State=Hover");
    assert_eq!(hovered.parent, Some(set.id));
    let (bare, main) = instance(&doc, "Bare");
    assert_eq!(main.id, hovered.id);
    assert!(inside(&doc, bare, "Bg").fills[0].visible, "a use without layers shows its state's");
    // A state the component doesn't have: its layers stay, unlinked.
    let lost = all(&doc, "Lost")[0];
    assert!(matches!(lost.kind, NodeKind::Group), "{:?}", lost.kind);
    assert!(inside(&doc, lost, "Label").parent == Some(lost.id));
    assert!(warnings.iter().any(|w| w.contains("state")), "{warnings:?}");
}

#[test]
fn the_main_on_the_canvas_keeps_its_own_layers() {
    // The canvas main says "Go!" where the stored definition says "Go".
    // A use without layers of its own shows the main's, not the stored definition's.
    let layers = json!([
        use_of("Button", "B1", 0.0, 0.0, None, true, button_layers("Go!", (0, 0, 255))),
        use_of("Bare", "B1", 200.0, 0.0, None, false, json!([])),
    ]);
    let (doc, _) = import(&file(layers, json!([button(json!([]))])), "Kit").unwrap();
    let main = doc.nodes().find(|n| matches!(n.kind, NodeKind::Component { .. })).unwrap();
    assert_eq!(chars(inside(&doc, main, "Label")), "Go!");
    let (bare, bare_main) = instance(&doc, "Bare");
    assert_eq!(bare_main.id, main.id);
    assert_eq!(chars(inside(&doc, bare, "Label")), "Go!");

    // A main showing its hover state: that variant holds the main's layers and stays in place.
    let states = json!([
        {"id": "s-default", "name": "Default", "group": {"children": button_layers("Go", (0, 0, 255))}},
        {"id": "s-hover", "name": "Hover", "group": {"children": button_layers("Go", (255, 0, 0))}},
    ]);
    let layers = json!([
        use_of("Button", "B1", 50.0, 60.0, Some("s-hover"), true, button_layers("Hovering", (255, 0, 0))),
        use_of("Bare hover", "B1", 300.0, 60.0, Some("s-hover"), false, json!([])),
        use_of("Bare default", "B1", 300.0, 200.0, Some("s-default"), false, json!([])),
    ]);
    let (doc, _) = import(&file(layers, json!([button(states.clone())])), "Kit").unwrap();
    let hover = doc.nodes().find(|n| n.name == "State=Hover").unwrap();
    let default = doc.nodes().find(|n| n.name == "State=Default").unwrap();
    assert_eq!(chars(inside(&doc, hover, "Label")), "Hovering");
    assert_eq!(chars(inside(&doc, default, "Label")), "Go");
    let (home, at) = (origin(&doc, all(&doc, "Home")[0]), origin(&doc, hover));
    assert!((at.x - home.x - 50.0).abs() < 1e-6 && (at.y - home.y - 60.0).abs() < 1e-6, "{at:?}");
    let (bare, main) = instance(&doc, "Bare hover");
    assert_eq!((main.id, chars(inside(&doc, bare, "Label"))), (hover.id, "Hovering"));
    let (bare, main) = instance(&doc, "Bare default");
    assert_eq!((main.id, chars(inside(&doc, bare, "Label"))), (default.id, "Go"));

    // A main showing a state its component doesn't have stays a group; the set is built from
    // the stored states on a page of its own.
    let layers = json!([use_of("Button", "B1", 0.0, 0.0, Some("s-gone"), true, button_layers("Odd", (1, 1, 1)))]);
    let (doc, warnings) = import(&file(layers, json!([button(states)])), "Kit").unwrap();
    assert!(matches!(all(&doc, "Button").iter().find(|n| n.parent != Some(doc.pages[1])).unwrap().kind, NodeKind::Group));
    let set = doc.nodes().find(|n| matches!(n.kind, NodeKind::ComponentSet { .. })).unwrap();
    assert_eq!(set.parent, Some(doc.pages[1]));
    assert!(!doc.subtree(set.id).into_iter().filter_map(|i| doc.node(i)).any(|n| matches!(&n.kind, NodeKind::Text(t) if t.characters == "Odd")));
    assert!(warnings.iter().any(|w| w.contains("state")), "{warnings:?}");
}

#[test]
fn a_state_named_on_a_component_without_states_is_a_group() {
    let layers = json!([
        use_of("Named", "B1", 0.0, 0.0, Some("s-what"), false, button_layers("Go", (0, 0, 255))),
        use_of("Bare named", "B1", 100.0, 0.0, Some("s-what"), false, json!([])),
    ]);
    let (doc, warnings) = import(&file(layers, json!([button(json!([]))])), "Kit").unwrap();
    assert!(matches!(all(&doc, "Named")[0].kind, NodeKind::Group));
    assert!(all(&doc, "Bare named").is_empty(), "nothing of its own to keep");
    assert!(warnings.iter().any(|w| w.contains("state")), "{warnings:?}");
    // The component's own state is known.
    let mut def = button(json!([]));
    def["meta"]["ux"]["stateId"] = json!("s-own");
    let layers = json!([use_of("Own", "B1", 0.0, 0.0, Some("s-own"), false, json!([]))]);
    let (doc, _) = import(&file(layers, json!([def])), "Kit").unwrap();
    instance(&doc, "Own");
}

#[test]
fn long_chains_of_components_stop_at_a_depth() {
    // Each definition holds a bare use of the next: no cycle, but each use expands the next one.
    // Longer than the nesting limit; without it, a long enough chain would overflow the stack.
    let defs: Vec<Value> = (0..40)
        .map(|i| {
            json!({"type": "syncRef", "name": format!("C{i}"), "meta": {"ux": {"symbolId": format!("C{i}")}},
                "group": {"children": [rect("Edge", 0.0, 0.0, 4.0, 4.0, (0, 0, 0)), use_of("Next", &format!("C{}", i + 1), 1.0, 1.0, None, false, json!([]))]}})
        })
        .collect();
    let layers = json!([use_of("Top", "C0", 0.0, 0.0, None, false, json!([]))]);
    let (doc, warnings) = import(&file(layers, Value::Array(defs)), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("nested too deep")), "{warnings:?}");
    assert!(doc.nodes().any(|n| matches!(n.kind, NodeKind::Instance { .. })));
}

#[test]
fn nested_uses_link_inside_mains_and_other_instances() {
    let icon = json!({"type": "group", "name": "Icon", "meta": {"ux": {"symbolId": "I1"}},
        "group": {"children": [rect("Dot", 0.0, 0.0, 10.0, 10.0, (0, 0, 0))]}});
    let card_layers = json!([
        rect("Card bg", 0.0, 0.0, 120.0, 80.0, (255, 255, 255)),
        use_of("Icon", "I1", 5.0, 5.0, None, false, json!([rect("Dot", 0.0, 0.0, 10.0, 10.0, (0, 0, 0))]))
    ]);
    let card = json!({"type": "syncRef", "name": "Card", "meta": {"ux": {"symbolId": "C1"}}, "group": {"children": card_layers}});
    let layers = json!([use_of("A card", "C1", 0.0, 0.0, None, false, card_layers)]);
    let (doc, warnings) = import(&file(layers, json!([icon, card])), "Kit").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (outer, card_main) = instance(&doc, "A card");
    assert_eq!(card_main.name, "Card");
    let nested: Vec<&Node> = doc.subtree(outer.id).into_iter().filter_map(|i| doc.node(i)).filter(|n| n.name == "Icon").collect();
    assert!(matches!(nested[0].kind, NodeKind::Instance { .. }), "{:?}", nested[0].kind);
    let in_main = inside(&doc, card_main, "Icon");
    let NodeKind::Instance { component, .. } = in_main.kind else { panic!("{:?}", in_main.kind) };
    assert_eq!(doc.node(component).unwrap().name, "Icon", "the old group-style definition is a component too");
}

#[test]
fn uses_that_cannot_be_mapped_are_groups_with_a_note() {
    let layers = json!([
        use_of("Orphan", "nowhere", 0.0, 0.0, None, false, json!([rect("Kept", 0.0, 0.0, 5.0, 5.0, (1, 2, 3))])),
        {"type": "syncRef", "name": "No link", "group": {"children": [rect("Also kept", 0.0, 0.0, 5.0, 5.0, (1, 2, 3))]}},
    ]);
    let (doc, warnings) = import(&file(layers, json!([])), "Kit").unwrap();
    for name in ["Orphan", "No link"] {
        let g = all(&doc, name)[0];
        assert!(matches!(g.kind, NodeKind::Group), "{name}: {:?}", g.kind);
    }
    assert!(all(&doc, "Kept").len() == 1 && all(&doc, "Also kept").len() == 1);
    assert!(warnings.iter().any(|w| w.contains("imported as groups")), "{warnings:?}");
    assert!(!doc.nodes().any(|n| matches!(n.kind, NodeKind::Instance { .. } | NodeKind::Component { .. })));
}

#[test]
fn junk_and_self_containing_components_do_not_panic() {
    // A definition whose layers use it, with nothing of their own: it would repeat forever.
    let looped = json!({"type": "syncRef", "name": "Loop", "meta": {"ux": {"symbolId": "L"}},
        "group": {"children": [rect("Edge", 0.0, 0.0, 4.0, 4.0, (0, 0, 0)), use_of("Again", "L", 1.0, 1.0, None, false, json!([]))]}});
    let junk_defs = json!([
        looped,
        {"type": "syncRef", "meta": {"ux": {"symbolId": "E"}}, "group": {"children": []}},
        {"type": "syncRef", "meta": {"ux": {"symbolId": "S", "states": [{"name": "x"}, 4, null, {"id": 7}, {"id": "ok", "group": 3}]}},
         "group": {"children": [rect("S bg", 0.0, 0.0, 4.0, 4.0, (0, 0, 0))]}},
        {"type": "syncRef", "meta": {"ux": {"symbolId": "T", "states": "many"}}, "group": {"children": [rect("T bg", 0.0, 0.0, 1.0, 1.0, (0, 0, 0))]}},
        {"meta": {"ux": {"symbolId": 5}}}, 3, null, "x",
    ]);
    let layers = json!([
        use_of("L use", "L", 0.0, 0.0, None, false, json!([])),
        use_of("Empty use", "E", 0.0, 0.0, None, false, json!([])),
        use_of("S use", "S", 0.0, 0.0, Some("ok"), false, json!([])),
        use_of("T use", "T", 0.0, 0.0, Some(""), true, json!([])),
        {"type": "syncRef", "syncSourceGuid": 9, "meta": {"ux": {"symbolId": ["L"], "stateId": {}}}, "group": {"children": "no"}},
        {"type": "syncRef", "syncSourceGuid": "S", "isMaster": "yes", "transform": {"tx": f64::MAX}, "group": 4},
        {"type": "group", "meta": {"ux": {"symbolId": ""}}, "group": {"children": []}},
    ]);
    let (doc, warnings) = import(&file(layers.clone(), junk_defs.clone()), "x").unwrap();
    assert!(warnings.iter().any(|w| w.contains("contain themselves")), "{warnings:?}");
    assert!(doc.nodes().any(|n| matches!(n.kind, NodeKind::Component { .. })));
    // The symbols list in other shapes, and deep nesting of uses.
    for symbols in [json!({"L": 1}), json!("x"), json!(null), json!([[]])] {
        import(&file(layers.clone(), symbols), "x").unwrap();
    }
    let mut deep = use_of("Deep", "L", 0.0, 0.0, None, false, json!([]));
    // Within the JSON reader's depth limit, so the layers are read.
    for _ in 0..30 {
        deep = use_of("Deep", "L", 0.0, 0.0, None, false, json!([deep]));
    }
    import(&file(json!([deep]), junk_defs), "x").unwrap();
}

#[test]
fn uses_whose_layers_have_no_namesake_in_the_main_are_groups() {
    // The label was renamed in this use: the editor couldn't link it, and a change to the main
    // would bring the main's label back in its place.
    let mut caption = label("Buy now");
    caption["name"] = json!("Caption");
    let layers = json!([
        use_of("Button", "B1", 0.0, 0.0, None, true, button_layers("Go", (0, 0, 255))),
        use_of("Renamed", "B1", 200.0, 0.0, None, false, json!([rect("Bg", 0.0, 0.0, 80.0, 40.0, (0, 0, 255)), caption])),
        // Fewer layers than the main's is fine: each still has its namesake there.
        use_of("Partial", "B1", 200.0, 100.0, None, false, json!([rect("Bg", 0.0, 0.0, 80.0, 40.0, (0, 0, 255))])),
    ]);
    let (doc, warnings) = import(&file(layers, json!([])), "Kit").unwrap();
    let renamed = all(&doc, "Renamed")[0];
    assert!(matches!(renamed.kind, NodeKind::Group), "{:?}", renamed.kind);
    assert_eq!(chars(inside(&doc, renamed, "Caption")), "Buy now");
    assert!(warnings.iter().any(|w| w.contains("don't match")), "{warnings:?}");
    instance(&doc, "Partial");
}

#[test]
fn clip_paths_clip_mains_and_uses() {
    // Old-style group components, clipped to the top left 50 × 50 of a 100 × 100 square.
    let clipped = |name: &str, x: f64, master: bool| {
        let mut ux = json!({"symbolId": "G1"});
        if master {
            ux["isMaster"] = json!(true);
        }
        json!({"type": "group", "name": name, "transform": at(x, 0.0), "style": {"clipPath": {"ref": "c1"}}, "meta": {"ux": ux},
            "group": {"children": [rect("Square", 0.0, 0.0, 100.0, 100.0, (9, 9, 9))]}})
    };
    let resources =
        json!({"clipPaths": {"c1": {"children": [{"type": "shape", "shape": {"type": "rect", "x": 0, "y": 0, "width": 50, "height": 50}}]}}});
    let (doc, warnings) = import(&file_with(json!([clipped("Main", 0.0, true), clipped("Use", 200.0, false)]), resources), "Kit").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (inst, main) = instance(&doc, "Use");
    for root in [inst, main] {
        let mask = doc.node(root.children[0]).unwrap();
        assert!(mask.is_mask && mask.width < inside(&doc, root, "Square").width, "{}: the clip masks the square", root.name);
    }
}

#[test]
fn bare_uses_stop_copying_past_the_budget() {
    let long = "x".repeat(4096);
    let layers: Vec<Value> = (0..40).map(|i| use_of(&format!("Copy {i}"), "B1", 0.0, 0.0, None, false, json!([]))).collect();
    let def = json!({"type": "syncRef", "name": "Button", "meta": {"ux": {"symbolId": "B1"}}, "group": {"children": [label(&long)]}});
    let bytes = file(Value::Array(layers), json!([def]));
    let count = |doc: &Document| doc.nodes().filter(|n| matches!(n.kind, NodeKind::Instance { .. })).count();
    let (doc, warnings) = import_copying(&bytes, "Kit", 10 * long.len()).unwrap();
    assert!(count(&doc) > 0 && count(&doc) < 40, "{} copies", count(&doc));
    assert!(warnings.iter().any(|w| w.contains("copies")), "{warnings:?}");
    let (doc, warnings) = import(&bytes, "Kit").unwrap();
    assert_eq!(count(&doc), 40, "{warnings:?}");
}

#[test]
fn prototype_links_on_a_components_page_main_are_kept() {
    let mut bg = rect("Bg", 0.0, 0.0, 80.0, 40.0, (0, 0, 255));
    bg["id"] = json!("bg");
    let def = json!({"type": "syncRef", "name": "Button", "meta": {"ux": {"symbolId": "B1"}}, "group": {"children": [bg]}});
    let links = json!({"interactions": {"bg": [{"triggerEvent": "tap", "action": "artboard-transition", "properties": {"destination": "a1"}}]}});
    // As `file` builds it, with no use on the canvas and a links file.
    let manifest = json!({"children": [{"path": "artwork", "children": [
        {"path": "artboard-a1", "name": "Home", "uxdesign#bounds": {"x": 0, "y": 0, "width": 600, "height": 400}}
    ]}]});
    let bytes = archive(&[
        ("manifest", manifest),
        ("artwork/artboard-a1/graphics/graphicContent.agc", json!({"children": [{"type": "artboard", "artboard": {"children": []}}]})),
        ("resources/graphics/graphicContent.agc", json!({"resources": {"meta": {"ux": {"symbols": [def]}}}})),
        ("interactions/interactions.json", links),
    ]);
    let (doc, warnings) = import(&bytes, "Kit").unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(doc.pages.len(), 2, "the main is on the components page");
    assert_eq!(all(&doc, "Bg")[0].interactions.len(), 1, "the main's layer keeps its link");
}

#[test]
fn definitions_with_all_their_artwork_in_states_are_components() {
    let states = json!([
        {"id": "s-a", "name": "On", "group": {"children": button_layers("On", (0, 255, 0))}},
        {"id": "s-b", "name": "Off", "group": {"children": button_layers("Off", (255, 0, 0))}},
    ]);
    let def = json!({"type": "syncRef", "name": "Toggle", "meta": {"ux": {"symbolId": "T1", "states": states}}, "group": {"children": []}});
    let layers = json!([use_of("Off use", "T1", 0.0, 0.0, Some("s-b"), false, json!([]))]);
    let (doc, warnings) = import(&file(layers, json!([def])), "Kit").unwrap();
    let (inst, main) = instance(&doc, "Off use");
    assert_eq!(main.name, "State=Off", "{warnings:?}");
    assert_eq!(chars(inside(&doc, inst, "Label")), "Off");
    // A sole state isn't a variant: its artwork is the component's.
    let states = json!([{"id": "s-only", "name": "Only", "group": {"children": button_layers("Only", (0, 0, 0))}}]);
    let def = json!({"type": "syncRef", "name": "Solo", "meta": {"ux": {"symbolId": "S1", "states": states}}, "group": {"children": []}});
    let layers = json!([use_of("Solo use", "S1", 0.0, 0.0, Some("s-only"), false, json!([]))]);
    let (doc, warnings) = import(&file(layers, json!([def])), "Kit").unwrap();
    let (inst, main) = instance(&doc, "Solo use");
    assert_eq!(main.name, "Solo", "{warnings:?}");
    assert_eq!(chars(inside(&doc, inst, "Label")), "Only");
}

#[test]
fn variant_names_stay_unique() {
    let states = json!([{"id": "a", "name": "Hover"}, {"id": "b", "name": "Hover 3"}, {"id": "c", "name": "Hover"}]);
    let (doc, _) = import(&file(json!([]), json!([button(states)])), "Kit").unwrap();
    let set = doc.nodes().find(|n| matches!(n.kind, NodeKind::ComponentSet { .. })).expect("a component set");
    let names: std::collections::BTreeSet<&str> = set.children.iter().filter_map(|c| doc.node(*c)).map(|c| c.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    // Names that differ only past what a layer name keeps.
    let long = |end: &str| format!("{}{end}", "a".repeat(300));
    let states = json!([{"id": "a", "name": long("1")}, {"id": "b", "name": long("2")}, {"id": "c", "name": format!("{}b", "a".repeat(193))}]);
    let (doc, _) = import(&file(json!([]), json!([button(states)])), "Kit").unwrap();
    let set = doc.nodes().find(|n| matches!(n.kind, NodeKind::ComponentSet { .. })).expect("a component set");
    let names: std::collections::BTreeSet<&str> = set.children.iter().filter_map(|c| doc.node(*c)).map(|c| c.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
}

#[test]
fn layers_of_another_kind_than_the_mains_keep_a_use_a_group() {
    // The main's "Label" is a rectangle; the use's is a text the editor couldn't carry onto it.
    let layers = json!([
        use_of(
            "Button",
            "B1",
            0.0,
            0.0,
            None,
            true,
            json!([rect("Bg", 0.0, 0.0, 80.0, 40.0, (0, 0, 255)), rect("Label", 10.0, 10.0, 60.0, 20.0, (1, 1, 1))])
        ),
        use_of("Texted", "B1", 200.0, 0.0, None, false, button_layers("Buy now", (0, 0, 255))),
    ]);
    let (doc, warnings) = import(&file(layers, json!([])), "Kit").unwrap();
    let texted = all(&doc, "Texted")[0];
    assert!(matches!(texted.kind, NodeKind::Group), "{:?}", texted.kind);
    assert_eq!(chars(inside(&doc, texted, "Label")), "Buy now");
    assert!(warnings.iter().any(|w| w.contains("don't match")), "{warnings:?}");
}

#[test]
fn a_use_without_layers_keeps_its_own_clip_path() {
    let square = || json!([rect("Square", 0.0, 0.0, 100.0, 100.0, (9, 9, 9))]);
    let clipped = |name: &str, sid: &str, x: f64, master: bool, clip: Option<&str>, layers: Value| {
        let mut u = use_of(name, sid, x, 0.0, None, master, layers);
        if let Some(c) = clip {
            u["style"] = json!({"clipPath": {"ref": c}});
        }
        u
    };
    let mask = |w: f64| json!({"children": [{"type": "shape", "shape": {"type": "rect", "x": 0, "y": 0, "width": w, "height": w}}]});
    let layers = json!([
        clipped("Main", "M1", 0.0, true, Some("big"), square()),
        clipped("Use", "M1", 200.0, false, Some("small"), json!([])),
        // Its main has no clip path the use's mask could link to.
        clipped("Plain", "P1", 0.0, true, None, square()),
        clipped("Loose", "P1", 200.0, false, Some("small"), json!([])),
    ]);
    let (doc, warnings) = import(&file_with(layers, json!({"clipPaths": {"big": mask(80.0), "small": mask(50.0)}})), "Kit").unwrap();
    let (inst, main) = instance(&doc, "Use");
    let (mi, mm) = (doc.node(inst.children[0]).unwrap(), doc.node(main.children[0]).unwrap());
    assert!(mi.is_mask && mm.is_mask && mi.width < mm.width, "the use's own clip, smaller than its main's");
    assert!(inside(&doc, inst, "Square").width > mi.width, "it clips the main's square");
    let loose = all(&doc, "Loose")[0];
    assert!(matches!(loose.kind, NodeKind::Group), "{:?}", loose.kind);
    let mask = doc.node(loose.children[0]).unwrap();
    assert!(mask.is_mask && inside(&doc, loose, "Square").width > mask.width, "the main's square, clipped");
    assert!(warnings.iter().any(|w| w.contains("don't match")), "{warnings:?}");
}

#[test]
fn copied_artwork_stops_at_the_budget() {
    let count = |doc: &Document, kind: fn(&NodeKind) -> bool| doc.nodes().filter(|n| kind(&n.kind)).count();
    let long = "x".repeat(4096);
    // States without layers of their own copy their definition's.
    let states: Vec<Value> = (0..40).map(|i| json!({"id": format!("s{i}"), "name": format!("S{i}")})).collect();
    let def = json!({"type": "syncRef", "name": "Big", "meta": {"ux": {"symbolId": "B1", "states": states}}, "group": {"children": [label(&long)]}});
    let bytes = file(json!([]), json!([def]));
    let variants = |doc: &Document| count(doc, |k| matches!(k, NodeKind::Component { .. }));
    let (doc, warnings) = import_copying(&bytes, "Kit", 10 * long.len()).unwrap();
    assert!(variants(&doc) > 0 && variants(&doc) < 40, "{} variants", variants(&doc));
    assert!(warnings.iter().any(|w| w.contains("copies")), "{warnings:?}");
    assert_eq!(variants(&import(&bytes, "Kit").unwrap().0), 40);

    // A label whose styled ranges make a large style table costs more to copy than the same label
    // without, however short its text.
    let text = "y";
    let mut ranged = label(text);
    ranged["meta"] = json!({"ux": {"rangedStyles": vec![json!({"length": 0, "fontSize": 9}); 200]}});
    let instances = |l: Value| {
        let def = json!({"type": "syncRef", "name": "L", "meta": {"ux": {"symbolId": "L1"}}, "group": {"children": [l]}});
        let uses: Vec<Value> = (0..40).map(|i| use_of(&format!("U{i}"), "L1", 0.0, 0.0, None, false, json!([]))).collect();
        let (doc, warnings) = import_copying(&file(Value::Array(uses), json!([def])), "Kit", 200_000).unwrap();
        (count(&doc, |k| matches!(k, NodeKind::Instance { .. })), warnings)
    };
    let ((plain, _), (styled, warnings)) = (instances(label(text)), instances(ranged));
    assert!(styled > 0 && styled < plain, "{styled} styled copies, {plain} plain");
    assert!(warnings.iter().any(|w| w.contains("copies")), "{warnings:?}");
    // So do many shadows, each a few bytes of the file.
    let mut shadowed = label(text);
    shadowed["style"]["filters"] = json!([{"type": "dropShadow", "params": {"dropShadows": vec![json!({}); 500]}}]);
    let (shadows, warnings) = instances(shadowed);
    assert!(shadows > 0 && shadows < plain, "{shadows} shadowed copies, {plain} plain");
    assert!(warnings.iter().any(|w| w.contains("copies")), "{warnings:?}");

    // States with layers of their own each repeat their definition's clip shape.
    let outline = format!("M0 0{}", "L1 1".repeat(5000));
    let states: Vec<Value> = (0..40)
        .map(|i| json!({"id": format!("s{i}"), "name": format!("S{i}"), "group": {"children": [rect("Own", 0.0, 0.0, 4.0, 4.0, (0, 0, 0))]}}))
        .collect();
    let def = json!({"type": "syncRef", "name": "Clipped", "style": {"clipPath": {"ref": "c"}}, "meta": {"ux": {"symbolId": "K1", "states": states}},
        "group": {"children": []}});
    let resources = json!({"meta": {"ux": {"symbols": [def]}}, "clipPaths": {"c": {"children": [{"type": "shape", "shape": {"type": "path", "path": outline}}]}}});
    let bytes = file_with(json!([]), resources);
    let masks = |doc: &Document| doc.nodes().filter(|n| n.is_mask).count();
    let (doc, warnings) = import_copying(&bytes, "Kit", 10 * outline.len()).unwrap();
    assert!(masks(&doc) > 0 && masks(&doc) < 40, "{} clip shapes", masks(&doc));
    assert!(warnings.iter().any(|w| w.contains("copies")), "{warnings:?}");
    assert_eq!(masks(&import(&bytes, "Kit").unwrap().0), 40);
}
