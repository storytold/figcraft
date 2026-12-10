//! Uno component code: a component is a `UserControl` whose constructor takes its properties as
//! optional named parameters, an instance constructs it passing the values it changes, and code
//! connect writes a `using` line and the connected snippet.

use crate::Session;
use crate::code_connect_tests::{card, code};
use crate::components::tests::{ex, idv};
use figcraft_doc::*;
use serde_json::{Value, json};

fn component_code(s: &mut Session, id: NodeId) -> Value {
    ex(s, "inspect.componentCode", json!({"id": id, "language": "uno"}))
}

fn usage(s: &mut Session, id: NodeId) -> String {
    component_code(s, id)["usage"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_component_is_a_control_whose_constructor_takes_its_properties() {
    let mut s = Session::new();
    let c = card(&mut s);
    let cs = code(&mut s, c, "uno");
    for want in [
        "public sealed partial class Card : UserControl\n",
        "    public Card(\n        bool showDot = true,\n        string title = \"Hello\")\n",
        ".Text(title)",
        ".Visibility(showDot ? Visibility.Visible : Visibility.Collapsed)",
    ] {
        assert!(cs.contains(want), "Uno has {want:?}:\n{cs}");
    }
    assert!(!cs.contains("\"Hello\")\n            .") && !cs.contains(".Text(\"Hello\")"), "the bound text reads the parameter:\n{cs}");
    // A local never takes a parameter's name: the "Title" layer's local is renamed.
    assert!(cs.contains("var title2 = new TextBlock()"), "{cs}");
    let v = component_code(&mut s, c);
    assert_eq!(v["language"], "uno");
    assert_eq!(v["definition"].as_str(), Some(cs.as_str()));
}

#[test]
fn an_instance_constructs_it_with_only_the_values_it_changes() {
    let mut s = Session::new();
    let c = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    assert_eq!(usage(&mut s, i), "new Card()\n", "defaults aren't passed");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Title": "Say \"hi\" {x}\nnow"}}));
    assert_eq!(usage(&mut s, i), "new Card(title: \"Say \\\"hi\\\" {x}\\nnow\")\n", "a C# literal, never interpolated");
    // inspect.code on an instance: the usings, the call as a comment (no statement may precede a
    // file-scoped namespace), then the definition.
    let cs = code(&mut s, i, "uno");
    let (call, ns) = (cs.find("// new Card(title:").unwrap_or(usize::MAX), cs.find("namespace MyApp;").unwrap_or(0));
    assert!(cs.starts_with("using ") && call < ns, "{cs}");
    assert!(cs[..ns].lines().all(|l| l.is_empty() || l.starts_with("using ") || l.starts_with("//")), "{cs}");
    // In a layer tree the instance is a call: its layers aren't spelled out.
    let screen = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 500, "width": 400, "height": 300, "name": "Home screen"})));
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 20, "y": 30, "parent": screen})));
    ex(&mut s, "instance.setProperties", json!({"ids": [nested], "properties": {"Show dot": false}}));
    let tree = code(&mut s, screen, "uno");
    assert!(tree.contains("var card = new Card(showDot: false)\n            .Canvas(left: 20, top: 30);"), "{tree}");
    assert!(!tree.contains("Hello"), "{tree}");
}

#[test]
fn a_variant_property_is_an_enum() {
    let mut s = Session::new();
    let variants: Vec<NodeId> = ["Default", "Hover"]
        .iter()
        .enumerate()
        .map(|(k, state)| {
            let f = idv(&ex(
                &mut s,
                "frame.create",
                json!({"x": k as f64 * 150.0, "y": 0, "width": 100, "height": 40, "name": format!("State={state}")}),
            ));
            idv(&ex(&mut s, "component.create", json!({"ids": [f]})))
        })
        .collect();
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants})));
    ex(&mut s, "node.set", json!({"id": set, "props": {"name": "Button"}}));
    let cs = code(&mut s, set, "uno");
    assert!(cs.contains("namespace MyApp;\n\npublic enum ButtonState { Default, Hover }\n\npublic sealed partial class Button"), "{cs}");
    assert!(cs.contains("        ButtonState state = ButtonState.Default)"), "{cs}");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 100})));
    assert_eq!(usage(&mut s, i), "new Button()\n");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Hover"}}));
    assert_eq!(usage(&mut s, i), "new Button(state: ButtonState.Hover)\n");
}

#[test]
fn an_instance_swap_is_an_element_and_a_slot_takes_built_content() {
    let mut s = Session::new();
    let icon = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 400, "width": 24, "height": 24, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let (heart, star) = (icon(&mut s, "Heart icon", 0.0), icon(&mut s, "Star icon", 50.0));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Panel"})));
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": heart, "x": 8, "y": 8, "parent": f})));
    let content = idv(&ex(&mut s, "frame.create", json!({"x": 10, "y": 50, "width": 280, "height": 140, "parent": f, "name": "Content"})));
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 40, "parent": content, "props": {"name": "Placeholder"}}));
    let panel = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.addProperty", json!({"id": panel, "name": "Icon", "type": "instanceSwap", "default": heart, "layer": nested}));
    ex(&mut s, "component.makeSlot", json!({"id": content}));
    let cs = code(&mut s, panel, "uno");
    for want in [
        "        Func<IEnumerable<FrameworkElement>>? content = null,\n",
        "        FrameworkElement? icon = null)\n",
        "        icon ??= new HeartIcon();\n",
        "var heartIcon = icon\n",
        "        if (content is not null)\n        {\n            foreach (var item in content())\n",
        "        else\n        {\n            // Placeholder\n",
    ] {
        assert!(cs.contains(want), "Uno has {want:?}:\n{cs}");
    }
    let i = idv(&ex(&mut s, "instance.create", json!({"component": panel, "x": 400, "y": 0})));
    assert_eq!(usage(&mut s, i), "new Panel()\n", "the main's content isn't passed");
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Icon": star}}));
    assert_eq!(usage(&mut s, i), "new Panel(icon: new StarIcon())\n");
    ex(&mut s, "instance.slotInsert", json!({"id": i, "slot": "Content", "component": heart, "replace": true}));
    let call = usage(&mut s, i);
    assert!(
        call.starts_with("new Panel(content: () =>\n{\n") && call.contains("new HeartIcon()") && call.contains("    return [heartIcon];\n}"),
        "{call}"
    );
}

#[test]
fn names_are_valid_csharp() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Grid"})));
    let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.addProperty", json!({"id": c, "name": "Event", "type": "boolean", "default": false}));
    let cs = code(&mut s, c, "uno");
    assert!(cs.contains("public sealed partial class GridComponent : UserControl"), "never hides WinUI's Grid:\n{cs}");
    assert!(cs.contains("        bool @event = false)"), "a keyword is written verbatim:\n{cs}");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 200, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Event": true}}));
    assert_eq!(usage(&mut s, i), "new GridComponent(@event: true)\n");
}

#[test]
fn a_wrapping_component_named_like_the_toolkit_panel_never_hides_it() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "FlexPanel"})));
    ex(&mut s, "node.set", json!({"id": f, "props": {"layout": "horizontal", "wrap": true}}));
    let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let cs = code(&mut s, c, "uno");
    assert!(cs.contains("public sealed partial class FlexPanelComponent : UserControl"), "{cs}");
    assert!(cs.contains("    public FlexPanelComponent(") && cs.contains("= new FlexPanel()"), "{cs}");
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 200, "y": 0})));
    assert_eq!(usage(&mut s, i), "new FlexPanelComponent()\n");
    // Nor the types the code of a wrapping layout's children names.
    for (k, name) in ["DependencyProperty", "Point", "UIElement"].into_iter().enumerate() {
        let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200 + 150 * k, "width": 100, "height": 100, "name": name})));
        let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
        let cs = code(&mut s, c, "uno");
        assert!(cs.contains(&format!("public sealed partial class {name}Component : UserControl")), "{cs}");
    }
}

#[test]
fn slot_content_filling_a_wrapping_slot_brings_the_toolkit_using_line() {
    let mut s = Session::new();
    let chip_frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 40, "height": 20, "name": "Chip"})));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [chip_frame]})));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Panel"})));
    let content = idv(&ex(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 280, "height": 180, "parent": f, "name": "Content"})));
    ex(&mut s, "node.set", json!({"id": content, "props": {"layout": "horizontal", "wrap": true}}));
    let panel = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.makeSlot", json!({"id": content}));
    // A screen without auto layout: the panel is a call, so no `FlexPanel` is constructed in it.
    let screen = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 400, "height": 300, "name": "Screen"})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": panel, "x": 0, "y": 0, "parent": screen})));
    let inserted = idv(&ex(&mut s, "instance.slotInsert", json!({"id": i, "slot": "Content", "component": chip, "replace": true})));
    ex(&mut s, "node.set", json!({"id": inserted, "props": {"sizingH": "fill"}}));
    let cs = code(&mut s, screen, "uno");
    assert!(cs.contains(".FlexPanel(grow: 1)") && !cs.contains("new FlexPanel("), "{cs}");
    assert_eq!(cs.matches("using Uno.Toolkit.UI;\n").count(), 1, "{cs}");
}

#[test]
fn a_wrapping_slot_keeps_content_that_ignores_it_at_its_offset_and_paint_order() {
    let mut s = Session::new();
    let chip_frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 40, "height": 20, "name": "Chip"})));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [chip_frame]})));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Panel"})));
    let content = idv(&ex(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 280, "height": 180, "parent": f, "name": "Content"})));
    ex(&mut s, "node.set", json!({"id": content, "props": {"layout": "horizontal", "wrap": true, "gap": 4, "crossGap": 6, "padding": 0}}));
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 20, "parent": content, "props": {"name": "Placeholder"}}));
    let pin = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 8, "height": 8, "parent": content, "props": {"name": "Pin"}})));
    ex(&mut s, "node.set", json!({"id": pin, "props": {"absolute": true, "x": 5, "y": 6}}));
    let panel = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.makeSlot", json!({"id": content}));
    let cs = code(&mut s, panel, "uno");
    // The panel has a canvas over it, declared first: content placed on a canvas goes there.
    let block = |b: &str| b.lines().map(|l| format!("        {l}\n")).collect::<String>();
    let host = block(
        "var contentOverlay = new Canvas();
var contentLayout = new FlexPanel()",
    );
    assert!(cs.contains(&host), "{cs}");
    let routing = block(
        "if (content is not null)
{
    foreach (var item in content())
    {
        if (item.ReadLocalValue(Canvas.LeftProperty) != DependencyProperty.UnsetValue)
        {
            contentOverlay.Children.Add(item);
        }
        else
        {
            contentLayout.Children.Add(item);
        }
    }
}
else
{",
    );
    assert!(cs.contains(&routing), "{cs}");
    // The default content, only when no content is passed: the pin goes with the placeholder it
    // paints over, at its offset from it, taking no place in the lines.
    let tail = cs.split("else\n        {").nth(1).unwrap_or_default();
    let adds: Vec<&str> = tail.lines().map(str::trim).filter(|l| l.contains(".Children.Add(")).collect();
    assert_eq!(
        adds[..4],
        [
            "placeholderStack.Children.Add(placeholder);",
            "placeholderOver.Children.Add(pin);",
            "placeholderStack.Children.Add(placeholderOver);",
            "contentLayout.Children.Add(placeholderStack);"
        ],
        "{cs}"
    );
    assert!(tail.contains(".Canvas(left: 5, top: 6)"), "{cs}");
    // The frame's local is not named after the slot's parameter.
    assert!(cs.contains("content2.Children.Add(contentLayout);\n        content2.Children.Add(contentOverlay);"), "{cs}");
    assert!(!cs.contains("isIndependentLayout") && !cs.contains("not mapped"), "{cs}");

    // Content passed in alone is placed on a canvas at its offset: the slot puts it over the panel.
    let i = idv(&ex(&mut s, "instance.create", json!({"component": panel, "x": 400, "y": 0})));
    let slot_insert = |s: &mut Session, replace: bool| {
        idv(&ex(s, "instance.slotInsert", json!({"id": i, "slot": "Content", "component": chip, "replace": replace})))
    };
    let absolute = |s: &mut Session, id: NodeId, x: f64| ex(s, "node.set", json!({"id": id, "props": {"absolute": true, "x": x, "y": 4}}));
    let below = slot_insert(&mut s, true);
    absolute(&mut s, below, 3.0);
    let call = usage(&mut s, i);
    assert!(call.contains("new Chip()") && call.contains(".Canvas(left: 3, top: 4)"), "{call}");
    assert!(!call.contains("isIndependentLayout") && !call.contains("not mapped"), "{call}");

    // Below, between and above two chips in the lines (at 0 and 44): each goes with the chip in
    // the lines just under it (the lowest, under it, for the one below them all).
    slot_insert(&mut s, false);
    let between = slot_insert(&mut s, false);
    absolute(&mut s, between, 10.0);
    slot_insert(&mut s, false);
    let above = slot_insert(&mut s, false);
    absolute(&mut s, above, 50.0);
    let call = usage(&mut s, i);
    let adds = |code: &str| code.lines().map(str::trim).filter(|l| l.contains(".Children.Add(")).map(str::to_string).collect::<Vec<_>>();
    let want = [
        "chip2Under.Children.Add(chip);",
        "chip2Stack.Children.Add(chip2Under);",
        "chip2Stack.Children.Add(chip2);",
        "chip2Over.Children.Add(chip3);",
        "chip2Stack.Children.Add(chip2Over);",
        "chip4Stack.Children.Add(chip4);",
        "chip4Over.Children.Add(chip5);",
        "chip4Stack.Children.Add(chip4Over);",
    ];
    assert_eq!(adds(&call), want, "{call}");
    assert!(call.contains("return [chip2Stack, chip4Stack];"), "{call}");
    for (var, left) in [("chip", 3), ("chip3", 10), ("chip5", 6)] {
        assert!(call.contains(&format!("var {var} = new Chip()\n        .Canvas(left: {left}, top: 4)")), "{var}: {call}");
    }
    // Kept at their offsets from the slot as its lines reflow.
    for (var, x) in [("chip", 3), ("chip3", 10), ("chip5", 50)] {
        assert!(call.contains(&format!("Canvas.SetLeft({var}, {x} - ")) && call.contains(&format!("Canvas.SetTop({var}, 4 - ")), "{var}: {call}");
    }
    assert!(!call.contains("not mapped"), "{call}");

    // First on top: the chips in the lines take the descending z-index, and the others go with
    // the chip just under them in that order (the setting comes from the main component).
    ex(&mut s, "node.set", json!({"id": content, "props": {"reverseZ": true}}));
    let call = usage(&mut s, i);
    let want = [
        "chip2Stack.Children.Add(chip2);",
        "chip2Over.Children.Add(chip);",
        "chip2Stack.Children.Add(chip2Over);",
        "chip4Under.Children.Add(chip5);",
        "chip4Stack.Children.Add(chip4Under);",
        "chip4Stack.Children.Add(chip4);",
        "chip4Over.Children.Add(chip3);",
        "chip4Stack.Children.Add(chip4Over);",
    ];
    assert_eq!(adds(&call), want, "{call}");
    assert!(call.contains("var chip2Stack = new Grid()\n        .Canvas(zIndex: 4);"), "{call}");
    assert!(call.contains("var chip4Stack = new Grid()\n        .Canvas(zIndex: 2);"), "{call}");
}

#[test]
fn content_alone_in_a_wrapping_slot_keeps_to_its_constraints() {
    let mut s = Session::new();
    let chip_frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 400, "width": 40, "height": 20, "name": "Chip"})));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [chip_frame]})));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Panel"})));
    let content = idv(&ex(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 280, "height": 180, "parent": f, "name": "Content"})));
    ex(&mut s, "node.set", json!({"id": content, "props": {"layout": "horizontal", "wrap": true, "padding": 0}}));
    let pin = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 8, "height": 8, "parent": content, "props": {"name": "Pin"}})));
    ex(
        &mut s,
        "node.set",
        json!({"id": pin, "props": {"absolute": true, "x": 5, "y": 6, "constraints": {"horizontal": "right", "vertical": "bottom"}}}),
    );
    let panel = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.makeSlot", json!({"id": content}));
    // The default content goes in the slot's canvas, and follows the slot's right and bottom edges.
    let cs = code(&mut s, panel, "uno");
    for want in [
        "contentOverlay.Children.Add(pin);",
        "if (pin.Parent is FrameworkElement pinCanvas)",
        "Canvas.SetLeft(pin, 5 + (pinCanvas.ActualWidth - 280));",
        "Canvas.SetTop(pin, 6 + (pinCanvas.ActualHeight - 180));",
    ] {
        assert!(cs.contains(want), "{want}: {cs}");
    }
    assert!(!cs.contains("not mapped"), "{cs}");
    // Content passed in alone, pinned to the right and bottom, too.
    let i = idv(&ex(&mut s, "instance.create", json!({"component": panel, "x": 400, "y": 0})));
    let inserted = idv(&ex(&mut s, "instance.slotInsert", json!({"id": i, "slot": "Content", "component": chip, "replace": true})));
    ex(
        &mut s,
        "node.set",
        json!({"id": inserted, "props": {"absolute": true, "x": 3, "y": 4, "constraints": {"horizontal": "right", "vertical": "bottom"}}}),
    );
    let call = usage(&mut s, i);
    for want in
        ["Canvas.SetLeft(chip, 3 + (chipCanvas.ActualWidth - 280));", "Canvas.SetTop(chip, 4 + (chipCanvas.ActualHeight - 180));", "return [chip];"]
    {
        assert!(call.contains(want), "{want}: {call}");
    }
    assert!(!call.contains("not mapped"), "{call}");
}

#[test]
fn code_connect_accepts_uno_with_a_using_line() {
    let mut s = Session::new();
    let c = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Title": "Buy"}}));
    let r = ex(&mut s, "codeConnect.set", json!({"id": c, "language": "uno", "importPath": "Acme.Ui", "name": "AcmeCard"}));
    assert_eq!(r["code"], "using Acme.Ui;\n\nnew AcmeCard(showDot: true, title: \"Hello\")\n", "the default template passes every property");
    assert_eq!(code(&mut s, i, "uno"), "using Acme.Ui;\n\nnew AcmeCard(showDot: true, title: \"Buy\")\n");
    let v = component_code(&mut s, i);
    assert_eq!(v["connected"]["import"], "using Acme.Ui;");
    // In a layer tree the connected snippet is the call, and its using comes first.
    let screen = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 500, "width": 400, "height": 300, "name": "Screen"})));
    ex(&mut s, "instance.create", json!({"component": c, "x": 0, "y": 0, "parent": screen}));
    let tree = code(&mut s, screen, "uno");
    assert!(tree.starts_with("using Acme.Ui;\n") && tree.contains("var card = new AcmeCard(showDot: true, title: \"Hello\")"), "{tree}");
    // An import path that isn't a namespace is refused.
    for bad in ["Acme Ui;", "Acme..Ui", "123Acme", ".Acme", "Acme.", "Acme.class"] {
        assert!(s.execute("codeConnect.set", &json!({"id": c, "language": "uno", "importPath": bad})).is_err(), "{bad}");
    }
    // So is a name that isn't a C# class name; a qualified one is kept.
    for bad in ["A$B", "Card$View", "Acme..Card", "Acme.", "class", "Ui.event"] {
        assert!(s.execute("codeConnect.set", &json!({"id": c, "language": "uno", "name": bad})).is_err(), "{bad}");
    }
    let r = ex(&mut s, "codeConnect.set", json!({"id": c, "language": "uno", "name": "Acme.Ui.Card", "template": "new Acme.Ui.Card()"}));
    assert!(r["code"].as_str().is_some_and(|c| c.contains("new Acme.Ui.Card(")), "{r}");
}
