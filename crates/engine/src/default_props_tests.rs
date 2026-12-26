//! Edit ▸ Set default properties (#2028): new rectangles, ellipses, polygons and stars drawn with
//! the tools take the properties of the layer it was set from, and new text takes a text layer's;
//! it no longer only copied them for Paste properties.

use figcraft_color::Color;
use figcraft_doc::{Node, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind, ToolId};

/// Run `cmd`, failing the test on an error.
fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// The layer `id` as it is now.
fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().node(id).unwrap().clone()
}

/// Draw with `tool` from `a` to `b` (a click when they're equal); the new layer.
fn draw(s: &mut Session, tool: ToolId, a: (f64, f64), b: (f64, f64)) -> NodeId {
    s.set_tool(tool);
    s.pointer(&PointerEvent::at(PointerKind::Down, a.0, a.1, 1.0)).unwrap();
    if a != b {
        s.pointer(&PointerEvent::at(PointerKind::Move, (a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, b.0, b.1, 1.0)).unwrap();
    }
    s.pointer(&PointerEvent::at(PointerKind::Up, b.0, b.1, 1.0)).unwrap();
    *s.selection().first().unwrap()
}

/// The first solid fill's colour of layer `n`.
fn fill(n: &Node) -> Option<Color> {
    n.fills.first().and_then(|p| p.solid_color())
}

/// A red, half-transparent rectangle with a 4 pt blue stroke and 12 pt corners.
fn styled(s: &mut Session) -> NodeId {
    let id = id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    ex(s, "node.set", json!({"id": id, "props": {"fill": "#FF0000", "stroke": "#0000FF", "strokeWeight": 4, "opacity": 0.5, "cornerRadius": 12}}));
    id
}

/// Rectangles, ellipses, polygons and stars drawn or clicked with their tools take the shape
/// defaults (corners only where a shape has them, its own drawn size); frames, lines and layers made
/// by commands keep their own look; undo takes a drawn shape away whole.
#[test]
fn new_shapes_drawn_with_the_tools_take_the_default_properties() {
    let mut s = Session::new();
    let source = styled(&mut s);
    let set = ex(&mut s, "edit.setDefaultProperties", json!({"id": source}));
    assert_eq!(set["for"], "shapes");
    let red = Some(Color::from_hex("#FF0000").unwrap());
    // Dragged and clicked (a click places a 100×100 shape) alike.
    for (tool, a, b) in
        [(ToolId::Rectangle, (200.0, 0.0), (300.0, 80.0)), (ToolId::Ellipse, (400.0, 0.0), (400.0, 0.0)), (ToolId::Star, (600.0, 0.0), (660.0, 60.0))]
    {
        let id = draw(&mut s, tool, a, b);
        let n = node(&s, id);
        assert_eq!(fill(&n), red, "{tool:?}");
        assert_eq!((n.stroke.weight, n.opacity), (4.0, 0.5), "{tool:?}");
        assert_eq!(n.strokes.first().and_then(|p| p.solid_color()), Some(Color::from_hex("#0000FF").unwrap()), "{tool:?}");
    }
    let rect = draw(&mut s, ToolId::Rectangle, (0.0, 200.0), (80.0, 260.0));
    assert_eq!(node(&s, rect).corners.radii, [12.0; 4], "corners go to layers with corners");
    assert_eq!((node(&s, rect).width, node(&s, rect).height), (80.0, 60.0), "the drawn size, not the source's");
    // Frames and lines keep their own look; a shape made by a command too.
    let frame = draw(&mut s, ToolId::Frame, (0.0, 400.0), (100.0, 500.0));
    assert_ne!(fill(&node(&s, frame)), red);
    let line = draw(&mut s, ToolId::Line, (0.0, 600.0), (100.0, 600.0));
    assert_ne!(node(&s, line).stroke.weight, 4.0);
    let made = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 700, "width": 10, "height": 10}))["id"]).unwrap();
    assert_ne!(fill(&node(&s, made)), red);
    // Undo takes a drawn shape away whole, defaults included.
    let drawn = draw(&mut s, ToolId::Polygon, (800.0, 0.0), (860.0, 60.0));
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(drawn).is_none());
}

/// Setting defaults no longer overwrites what Copy properties copied.
#[test]
fn setting_defaults_leaves_the_copied_properties_alone() {
    let mut s = Session::new();
    let copied = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": copied, "props": {"fill": "#00FF00"}}));
    ex(&mut s, "edit.copyProperties", json!({"id": copied}));
    let source = styled(&mut s);
    ex(&mut s, "edit.setDefaultProperties", json!({"id": source}));
    let target = id_of(&ex(&mut s, "shape.ellipse", json!({"x": 0, "y": 100, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "edit.pasteProperties", json!({"ids": [target]}));
    assert_eq!(fill(&node(&s, target)), Some(Color::from_hex("#00FF00").unwrap()), "Paste properties pastes what was copied");
}

/// A text layer sets the defaults of new text (its font and fills, laid out at that size), and the
/// shapes' defaults stay as they were.
#[test]
fn new_text_takes_a_text_layers_defaults_and_shapes_keep_theirs() {
    let mut s = Session::new();
    let shape = styled(&mut s);
    ex(&mut s, "edit.setDefaultProperties", json!({"id": shape}));
    let text = id_of(&ex(&mut s, "text.create", json!({"text": "Title", "x": 0, "y": 200}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": text, "props": {"fontSize": 32, "fill": "#008000"}}));
    let set = ex(&mut s, "edit.setDefaultProperties", json!({"id": text}));
    assert_eq!(set["for"], "text");
    let id = draw(&mut s, ToolId::Text, (300.0, 300.0), (300.0, 300.0));
    let n = node(&s, id);
    let NodeKind::Text(t) = &n.kind else { panic!("a text layer") };
    assert_eq!(t.style.font_size, 32.0);
    assert_eq!(fill(&n), Some(Color::from_hex("#008000").unwrap()));
    assert!(n.height > 30.0, "laid out at the default size: {}", n.height);
    // The shapes' defaults are still the rectangle's.
    let rect = draw(&mut s, ToolId::Rectangle, (0.0, 500.0), (80.0, 560.0));
    assert_eq!(fill(&node(&s, rect)), Some(Color::from_hex("#FF0000").unwrap()));
}

/// With New shapes use the selected layer's colour on (#3476), a shape drawn or clicked takes the
/// selected layer's solid fill over the default properties, even after deselection (#3790).
/// A selected layer without a solid fill keeps the default. Off, the selection changes nothing.
#[test]
fn new_shapes_take_the_selected_layers_color_when_the_preference_is_on() {
    fn drawn_fill(s: &mut Session, tool: ToolId, a: (f64, f64), b: (f64, f64)) -> Option<Color> {
        let id = draw(s, tool, a, b);
        fill(&node(s, id))
    }
    let mut s = Session::new();
    let grey = drawn_fill(&mut s, ToolId::Rectangle, (0.0, 0.0), (40.0, 40.0));
    let green = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 100, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": green, "props": {"fill": "#00FF00"}}));
    let green_color = fill(&node(&s, green));
    // Off (the default): the selection doesn't colour new shapes.
    ex(&mut s, "select.set", json!({"ids": [green]}));
    assert_eq!(drawn_fill(&mut s, ToolId::Ellipse, (200.0, 0.0), (260.0, 60.0)), grey);
    assert_eq!(ex(&mut s, "pref.shapeColorFromSelection", json!({}))["on"], true);
    // Drawn and clicked alike, and over the default properties.
    let red = styled(&mut s);
    ex(&mut s, "edit.setDefaultProperties", json!({"id": red}));
    for (tool, a, b) in [(ToolId::Star, (300.0, 0.0), (360.0, 60.0)), (ToolId::Polygon, (400.0, 0.0), (400.0, 0.0))] {
        ex(&mut s, "select.set", json!({"ids": [green]}));
        assert_eq!(drawn_fill(&mut s, tool, a, b), green_color, "{tool:?}");
    }
    // Clearing the selection keeps the colour, but selecting a line (no fill) uses the defaults.
    ex(&mut s, "select.none", json!({}));
    let red_color = Some(Color::from_hex("#FF0000").unwrap());
    assert_eq!(drawn_fill(&mut s, ToolId::Rectangle, (500.0, 0.0), (560.0, 60.0)), green_color);
    draw(&mut s, ToolId::Line, (600.0, 0.0), (700.0, 0.0));
    assert_eq!(drawn_fill(&mut s, ToolId::Rectangle, (600.0, 100.0), (660.0, 160.0)), red_color);
}

#[test]
fn deselecting_remembers_the_edited_fill_only_in_this_document() {
    let mut s = Session::new();
    ex(&mut s, "pref.shapeColorFromSelection", json!({"on": true}));
    let source = styled(&mut s);
    ex(&mut s, "select.set", json!({"ids": [source]}));
    ex(&mut s, "node.set", json!({"id": source, "props": {"fill": "#1276B880"}}));
    let expected = node(&s, source).fills;
    // Click the empty canvas. Even a second deselect must leave the colour available.
    s.set_tool(ToolId::Move);
    for kind in [PointerKind::Down, PointerKind::Up] {
        s.pointer(&PointerEvent::at(kind, 150.0, 150.0, 1.0)).unwrap();
    }
    assert!(s.selection().is_empty());
    ex(&mut s, "select.none", json!({}));
    let clicked = draw(&mut s, ToolId::Ellipse, (300.0, 0.0), (300.0, 0.0));
    assert_eq!(node(&s, clicked).fills, expected);
    ex(&mut s, "select.none", json!({}));
    ex(&mut s, "pref.shapeColorFromSelection", json!({"on": false}));
    let off = draw(&mut s, ToolId::Star, (400.0, 0.0), (460.0, 60.0));
    assert_ne!(node(&s, off).fills, expected);
    ex(&mut s, "pref.shapeColorFromSelection", json!({"on": true}));
    ex(&mut s, "file.new", json!({}));
    let other = draw(&mut s, ToolId::Rectangle, (0.0, 0.0), (60.0, 60.0));
    assert_ne!(node(&s, other).fills, expected);
}

/// Default properties whose fill follows a colour variable or a paint style don't win the fill
/// back from the selected layer's colour: the new shape keeps the selected colour, with no link to
/// the default's variable or style, also after that variable changes.
#[test]
fn the_selected_color_drops_the_default_fills_variable_and_style() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light"]}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#FF0000"}));
    let bound = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "fill", "variable": "accent"}));
    let styled = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": styled, "props": {"fill": "#0000FF"}}));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "from": styled}));
    ex(&mut s, "style.apply", json!({"ids": [styled], "style": "Brand"}));
    let green = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 100, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": green, "props": {"fill": "#00FF00"}}));
    let green_color = fill(&node(&s, green));
    ex(&mut s, "pref.shapeColorFromSelection", json!({"on": true}));
    for (i, source) in [bound, styled].into_iter().enumerate() {
        ex(&mut s, "edit.setDefaultProperties", json!({"id": source}));
        ex(&mut s, "select.set", json!({"ids": [green]}));
        let x = 300.0 + 100.0 * i as f64;
        let id = draw(&mut s, ToolId::Rectangle, (x, 0.0), (x + 60.0, 60.0));
        ex(&mut s, "variable.set", json!({"variable": "accent", "value": "#FF00FF"}));
        let n = node(&s, id);
        assert_eq!(fill(&n), green_color, "source {i}");
        assert!(n.styles.fill.is_none() && n.bound.is_empty(), "source {i}: {:?} {:?}", n.styles.fill, n.bound);
    }
}

#[test]
fn deletion_and_page_changes_keep_the_latest_selected_fill() {
    for command in ["edit.delete", "page.add", "page.select", "view.nextPage", "view.prevPage", "page.delete"] {
        let mut s = Session::new();
        ex(&mut s, "pref.shapeColorFromSelection", json!({"on": true}));
        ex(&mut s, "page.add", json!({}));
        if command == "view.nextPage" {
            ex(&mut s, "page.select", json!({"index": 0}));
        }
        let red = styled(&mut s);
        s.set_selection(vec![red]);
        ex(&mut s, "select.none", json!({}));
        let blue = styled(&mut s);
        s.set_selection(vec![blue]);
        ex(&mut s, "node.set", json!({"id": blue, "props": {"fill": "#0000FF"}}));
        let expected = node(&s, blue).fills;
        ex(&mut s, command, if command == "page.select" { json!({"index": 0}) } else { json!({}) });
        assert!(s.selection().is_empty(), "{command}");
        let drawn = draw(&mut s, ToolId::Rectangle, (200.0, 0.0), (260.0, 60.0));
        assert_eq!(node(&s, drawn).fills, expected, "{command}");
    }
}
