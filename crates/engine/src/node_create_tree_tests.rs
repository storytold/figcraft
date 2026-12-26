//! `node.create {children}` builds a layer with the layers inside it in one command (#2185): one
//! undo step, a result that mirrors the tree, and a refused child that names its place and leaves
//! nothing behind.

use serde_json::{Value, json};

use crate::{EngineError, Session};

fn id(v: &Value) -> crate::NodeId {
    crate::params::id_of(v).unwrap()
}

fn card() -> Value {
    json!({"type": "frame", "name": "Card", "width": 320, "props": {"layout": "vertical", "gap": 8, "padding": 16}, "children": [
        {"type": "text", "name": "Title", "text": "Title"},
        {"type": "frame", "name": "Button", "width": 120, "height": 40, "props": {"layout": "horizontal"}, "children": [
            {"type": "text", "name": "Label", "text": "Go"}
        ]}
    ]})
}

#[test]
fn a_layer_is_made_with_its_children_in_one_undo_step() {
    let mut s = Session::new();
    let undo = s.ds().unwrap().history.undo.len();
    let out = s.execute("node.create", &card()).unwrap();
    let (card, title, button, label) =
        (id(&out["id"]), id(&out["children"][0]["id"]), id(&out["children"][1]["id"]), id(&out["children"][1]["children"][0]["id"]));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(card).unwrap().children, [title, button], "in the order listed");
    assert_eq!(doc.node(button).unwrap().children, [label]);
    assert_eq!(doc.node(label).unwrap().name, "Label");
    assert!(doc.node(card).unwrap().height > doc.node(button).unwrap().height, "the card's layout holds its children");
    assert_eq!(s.ds().unwrap().selection, [card], "the layer asked for is selected, not its children");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo + 1);
    s.undo().unwrap();
    assert!(!s.doc().unwrap().contains(card) && !s.doc().unwrap().contains(label));
}

#[test]
fn a_refused_child_names_its_place_and_nothing_is_made() {
    let mut s = Session::new();
    let before = s.doc().unwrap().nodes().count();
    let mut tree = card();
    tree["children"][1]["children"][0]["colour"] = json!("#f00");
    let Err(EngineError::BadParams { msg, .. }) = s.execute("node.create", &tree) else { panic!("refused") };
    assert!(msg.starts_with("children[1].children[0]: ") && msg.contains("colour"), "{msg}");
    tree["children"][1]["children"][0] = json!({"type": "text", "parent": 1});
    let Err(EngineError::BadParams { msg, .. }) = s.execute("node.create", &tree) else { panic!("refused") };
    assert!(msg.starts_with("children[1].children[0]: "), "{msg}");
    assert_eq!(s.doc().unwrap().nodes().count(), before, "rolled back whole");
}

const LOGO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="20" height="20" fill="#f00"/><circle cx="30" cy="10" r="8" fill="none" stroke="#00f" stroke-opacity="0.5"/></svg>"##;

/// A 4×2 PNG of one colour.
const PHOTO: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAACCAIAAADwyuo0AAAAEElEQVR4nGPQWBAARwzIHABwmgjB/TIdkAAAAABJRU5ErkJggg==";

fn step(command: &str, name: Option<&str>, params: Value) -> crate::BatchStep {
    crate::BatchStep { command: command.into(), params, name: name.map(str::to_string) }
}

/// A component `Tile` with a `Photo` and, in `Text`, a `Label`; another `Label` is beside them.
fn tile() -> crate::BatchStep {
    let tree = json!({"type": "component", "name": "Tile", "x": 2000, "props": {"layout": "vertical", "gap": 4}, "children": [
        {"type": "rectangle", "name": "Photo", "width": 60, "height": 30},
        {"type": "frame", "name": "Text", "props": {"layout": "vertical"}, "children": [
            {"type": "text", "name": "Heading", "text": "Heading"},
            {"type": "text", "name": "Label", "text": "Label"}]},
        {"type": "text", "name": "Label", "text": "Other"}
    ]});
    step("node.create", Some("tile"), tree)
}

fn texts(s: &Session, root: crate::NodeId) -> Vec<String> {
    let doc = s.doc().unwrap();
    doc.subtree(root).into_iter().filter_map(|i| doc.node(i)?.kind.text().map(|t| t.characters.clone())).collect()
}

#[test]
fn one_command_builds_a_page_with_an_image_an_svg_and_instances() {
    let mut s = Session::new();
    s.batch("tile", &[tile()]).unwrap();
    let tile = s.ds().unwrap().selection[0];
    let undo = s.ds().unwrap().history.undo.len();
    let out = s
        .execute(
            "node.create",
            &json!({"type": "frame", "name": "Page", "width": 400, "props": {"layout": "vertical", "gap": 10, "padding": 20}, "children": [
                {"type": "svg", "as": "logo", "data": LOGO, "height": 40, "color": "#123456"},
                {"type": "text", "as": "title", "text": "Lakes"},
                {"type": "image", "as": "photo", "data": PHOTO, "height": 100, "props": {"sizingH": "fill"}},
                {"type": "instance", "as": "one", "component": tile, "props": {"sizingH": "fill"},
                 "overrides": {"Heading": {"text": "One", "fill": "#ff0000"}, "Text/Label": {"text": "first"}, "Photo": {"image": {"data": PHOTO}}}},
                {"type": "instance", "as": "two", "component": tile, "x": 300, "y": 5, "width": 90, "overrides": {"Heading": {"text": "Two"}}, "props": {"absolute": true}}
            ]}),
        )
        .unwrap();
    let named = |n: &str| id(&out["named"][n]);
    assert_eq!(named("title"), id(&out["children"][1]["id"]));
    assert_eq!(s.ds().unwrap().history.undo.len(), undo + 1);
    assert_eq!(s.ds().unwrap().selection, [id(&out["id"])]);

    let check = |s: &Session| {
        let doc = s.doc().unwrap();
        let node = |n: &str| doc.node(named(n)).unwrap();
        assert_eq!((node("logo").width, node("logo").height), (80.0, 40.0), "one side keeps the proportions");
        let paints: Vec<_> =
            doc.subtree(named("logo")).into_iter().filter_map(|i| doc.node(i)).flat_map(|n| n.fills.iter().chain(&n.strokes)).collect();
        assert_eq!(paints.len(), 2);
        assert!(paints.iter().all(|p| p.solid_color().unwrap().to_hex() == "123456"));
        assert!(paints.iter().any(|p| (p.opacity - 0.5).abs() < 0.01), "the stroke keeps its opacity");
        assert_eq!((node("photo").width, node("photo").height), (360.0, 100.0), "fills the page's width");
        assert!(matches!(node("photo").fills[0].kind, figcraft_color::PaintKind::Image(_)));
        assert_eq!(texts(s, named("one")), ["One", "first", "Other"]);
        assert_eq!(texts(s, named("two")), ["Two", "Label", "Other"]);
        assert_eq!(node("one").width, 360.0);
        assert_eq!((node("two").width, node("two").transform.as_coeffs()[4]), (90.0, 300.0), "placed beside the layout");
        let shown = doc.subtree(named("one")).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == "Photo").unwrap();
        assert!(matches!(shown.fills[0].kind, figcraft_color::PaintKind::Image(_)));
    };
    check(&s);
    // The changes are the instances' own: a rebuild from the main component keeps them.
    let gap = json!({"ids": [tile], "props": {"gap": 12}});
    s.execute("node.set", &gap).unwrap();
    s.execute("node.create", &json!({"type": "rectangle", "parent": tile, "width": 5, "height": 5})).unwrap();
    check(&s);
}

#[test]
fn an_svgs_colour_keeps_the_opacity_and_the_missing_fills_of_its_text() {
    let mut s = Session::new();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="60"><text y="20" font-size="16" fill="#f00" fill-opacity="0.5">Soft <tspan fill="#0f0">run</tspan></text><text y="50" font-size="16" fill="none" stroke="#00f">Line</text></svg>"##;
    let out = s.execute("node.create", &json!({"type": "svg", "data": svg, "color": "#123456"})).unwrap();
    let doc = s.doc().unwrap();
    let texts: Vec<_> = doc.subtree(id(&out["id"])).into_iter().filter_map(|i| doc.node(i)).filter(|n| n.kind.text().is_some()).collect();
    let mut paints = Vec::new();
    for n in &texts {
        paints.extend(n.fills.iter().chain(&n.strokes));
        paints.extend(n.kind.text().unwrap().runs.iter().filter_map(|r| r.style.fills.as_ref()).flatten());
    }
    assert!(paints.len() >= 2 && paints.iter().all(|p| p.solid_color().unwrap().to_hex() == "123456"), "{paints:?}");
    assert!(texts.iter().any(|n| n.fills.iter().any(|p| (p.opacity - 0.5).abs() < 0.01)));
    assert!(texts.iter().any(|n| n.fills.is_empty() && !n.strokes.is_empty()));
}

#[test]
fn an_instance_keeps_the_name_it_is_given() {
    let mut s = Session::new();
    let card = json!({"type": "component", "name": "Card", "children": [{"type": "text", "as": "title", "text": "Card"}]});
    let made = s.execute("node.create", &card).unwrap();
    s.execute("component.addProperty", &json!({"id": made["named"]["title"], "name": "Title", "type": "text"})).unwrap();
    let params = json!({"type": "instance", "name": "Mine", "component": made["id"], "properties": {"Title": "Hello"}});
    let one = id(&s.execute("node.create", &params).unwrap()["id"]);
    s.execute("node.create", &json!({"type": "rectangle", "parent": made["id"]})).unwrap();
    assert_eq!(s.doc().unwrap().node(one).unwrap().name, "Mine");
    assert_eq!(texts(&s, one), ["Hello"]);
}

#[test]
fn a_later_step_takes_a_layer_of_the_tree_by_its_name() {
    let mut s = Session::new();
    let page = json!({"type": "frame", "as": "page", "children": [{"type": "frame", "children": [{"type": "text", "as": "title", "text": "Old"}]}]});
    let steps = [
        tile(),
        step("node.create", None, page.clone()),
        step("node.set", None, json!({"ids": [{"$ref": "title"}], "props": {"text": "New"}})),
        step("node.create", None, json!({"type": "instance", "parent": {"$ref": "page"}, "component": {"$ref": "tile"}})),
    ];
    let out = s.batch("page", &steps).unwrap();
    let root = id(&out[1]["id"]);
    assert_eq!(texts(&s, root), ["New", "Heading", "Label", "Other"]);

    // A name used twice is refused before anything runs, in one tree or over two steps.
    let count = s.doc().unwrap().nodes().count();
    let mut twice = page.clone();
    twice["children"][0]["as"] = json!("title");
    let e = s.execute("node.create", &twice).unwrap_err().to_string();
    assert!(e.contains("\"title\" names two layers"), "{e}");
    twice["children"][0]["as"] = json!("");
    let e = s.execute("node.create", &twice).unwrap_err().to_string();
    assert!(e.contains("children[0]: `as` must be a name"), "{e}");
    let e = s.batch("twice", &[step("node.create", None, page), step("frame.create", Some("title"), json!({}))]).unwrap_err().to_string();
    assert!(e.contains("step 1") && e.contains("\"title\""), "{e}");
    assert_eq!(s.doc().unwrap().nodes().count(), count);
}

#[test]
fn a_refused_image_svg_or_instance_names_its_place_and_nothing_is_made() {
    let mut s = Session::new();
    s.batch("tile", &[tile()]).unwrap();
    let tile = s.ds().unwrap().selection[0];
    let (count, images) = (s.doc().unwrap().nodes().count(), s.doc().unwrap().images.len());
    for (child, why) in [
        (json!({"type": "image", "path": "no such file.png"}), "no such file.png"),
        (json!({"type": "image", "data": PHOTO, "mode": "stretch"}), "fill|fit|crop|tile"),
        (json!({"type": "svg", "data": "<svg"}), ""),
        (json!({"type": "svg", "data": LOGO, "children": []}), "takes no `children`"),
        (json!({"type": "frame", "color": "#f00"}), "`color` is for type svg"),
        (json!({"type": "instance", "component": 1}), "`component` must be"),
        (json!({"type": "instance", "component": tile, "properties": {"Nope": 1}}), "Nope"),
        (json!({"type": "instance", "component": tile, "overrides": {"Titel": {"text": "x"}}}), "it has Photo, Text, Heading"),
        (json!({"type": "instance", "component": tile, "overrides": {"Label": {"text": "x"}}}), "2 layers have this name"),
        (json!({"type": "instance", "component": tile, "overrides": {"Heading": {"colour": "red"}}}), "`overrides` \"Heading\": "),
    ] {
        let tree = json!({"type": "frame", "children": [{"type": "image", "data": PHOTO}, {"type": "frame", "children": [child]}]});
        let e = s.execute("node.create", &tree).unwrap_err();
        let EngineError::BadParams { msg, .. } = &e else { panic!("{e:?}") };
        assert!(msg.starts_with("children[1].children[0]: ") && msg.contains(why), "{msg}");
        assert_eq!((s.doc().unwrap().nodes().count(), s.doc().unwrap().images.len()), (count, images), "{msg}");
    }
}

#[test]
fn an_override_takes_the_place_of_the_variable_bound_to_it() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Copy", "modes": ["Default"]})).unwrap();
    for (name, kind, value) in [("label", "string", json!("Bound")), ("wide", "number", json!(120)), ("ink", "color", json!("#00ff00"))] {
        s.execute("variable.create", &json!({"collection": "Copy", "name": name, "type": kind, "value": value})).unwrap();
    }
    let main = json!({"type": "component", "name": "Button", "width": 80, "height": 40, "children": [
        {"type": "text", "as": "label", "name": "Label", "text": "Go"}
    ]});
    let made = s.execute("node.create", &main).unwrap();
    let (button, label) = (id(&made["id"]), id(&made["named"]["label"]));
    for (layer, field, variable) in [(label, "characters", "label"), (label, "fill", "ink"), (button, "width", "wide")] {
        s.execute("variable.bind", &json!({"ids": [layer], "field": field, "variable": variable})).unwrap();
    }
    let page = json!({"type": "frame", "width": 600, "height": 200, "children": [
        {"type": "instance", "as": "own", "component": button, "width": 200, "overrides": {"Label": {"text": "Book now", "fill": "#ff0000"}}},
        {"type": "instance", "as": "plain", "component": button}
    ]});
    let made = s.execute("node.create", &page).unwrap();
    let (own, plain) = (id(&made["named"]["own"]), id(&made["named"]["plain"]));
    let shown = |s: &Session, root| {
        let doc = s.doc().unwrap();
        let label = doc.subtree(root).into_iter().filter_map(|i| doc.node(i)).find(|n| n.name == "Label").unwrap();
        (texts(s, root).concat(), label.fills[0].solid_color().unwrap().to_hex(), doc.node(root).unwrap().width)
    };
    let mine = ("Book now".to_string(), "FF0000".to_string(), 200.0);
    let bound = |text: &str| (text.to_string(), "00FF00".to_string(), 120.0);
    assert_eq!((shown(&s, own), shown(&s, plain)), (mine.clone(), bound("Bound")));
    // Neither an edit of the main component nor one of the variable brings the variable's text back.
    s.execute("node.set", &json!({"ids": [label], "props": {"fontSize": 20}})).unwrap();
    s.execute("node.create", &json!({"type": "rectangle", "parent": button, "width": 5, "height": 5})).unwrap();
    assert_eq!((shown(&s, own), shown(&s, plain)), (mine.clone(), bound("Bound")));
    s.execute("variable.set", &json!({"variable": "label", "value": "Changed"})).unwrap();
    assert_eq!((shown(&s, own), shown(&s, plain)), (mine, bound("Changed")));
}

#[test]
fn a_reference_that_could_bring_names_is_refused_before_any_step_runs() {
    let mut s = Session::new();
    let count = s.doc().unwrap().nodes().count();
    let tree = json!({"$step": 0, "field": "tree"});
    for (params, why) in [
        (tree.clone(), "can't stand for a whole layer"),
        (json!({"type": "frame", "children": tree}), "can't stand for `children`"),
        (json!({"type": "frame", "children": [{"type": "frame", "children": [tree]}]}), "children[0].children[0]: a reference can't stand"),
        (json!({"type": "frame", "children": [{"type": "text", "as": {"$ref": "title"}}]}), "children[0]: `as` must be a name"),
    ] {
        // The first step has a name the tree could bring a second time.
        let steps = [step("node.create", Some("title"), json!({"type": "frame"})), step("node.create", None, params)];
        let e = s.batch("names", &steps).unwrap_err().to_string();
        assert!(e.contains("step 1") && e.contains(why), "{e}");
        // Going on after a failed step would keep the first one, had it run.
        let e = s.batch_continue("names", &steps).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!(s.doc().unwrap().nodes().count(), count);
    }
}
