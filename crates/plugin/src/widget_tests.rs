//! Widgets (ABI v3): descriptions are validated (sizes, counts, depth, numbers, colours, images)
//! and reported by `widget_render`; manifests ask for API 3; junk never gets through.

use serde_json::{Value, json};

use crate::widget::{MAX_FIELD_CHARS, MAX_IMAGE_BYTES, MAX_NODES, MAX_STATE_BYTES, clean_field};
use crate::{Host, Instance, Limits, Manifest, MenuKind, WidgetKind, WidgetRender};

struct Quiet;

impl Host for Quiet {
    fn call(&mut self, _command: &str, _params: &str) -> Result<String, String> {
        Ok("{}".into())
    }
    fn selection(&mut self) -> String {
        "[]".into()
    }
    fn notify(&mut self, _message: &str) {}
}

fn parse(v: Value) -> Result<WidgetRender, String> {
    WidgetRender::parse(&v.to_string())
}

#[test]
fn descriptions_are_checked_and_normalised() {
    let w = parse(
        json!({"state": {"n": 2}, "root": {"type": "frame", "layout": "horizontal", "gap": 8, "padding": 12, "fill": "#fff", "justify": "center",
        "children": [{"type": "text", "text": "2", "size": 24, "color": "#112233", "bold": true},
                     {"type": "rectangle", "target": "inc", "width": 24, "height": 24, "radius": 4, "fill": "0d99ff80"}]}}),
    )
    .unwrap();
    assert_eq!(w.root.fill.as_deref(), Some("#FFFFFF"), "colours come out as #RRGGBB(AA)");
    assert_eq!(w.root.children[1].fill.as_deref(), Some("#0D99FF80"));
    assert_eq!(w.root.children[0].kind, WidgetKind::Text);
    assert_eq!(w.state, Some(json!({"n": 2}).as_object().unwrap().clone()));
    assert!(parse(json!({"root": {"type": "frame"}})).unwrap().state.is_none(), "no state: keep the old one");
}

#[test]
fn junk_descriptions_are_refused() {
    let deep = (0..20).fold(json!({"type": "frame"}), |inner, _| json!({"type": "frame", "children": [inner]}));
    let wide = json!({"root": {"type": "frame", "children": vec![json!({"type": "rectangle"}); MAX_NODES]}});
    let image = |bytes: usize| json!({"root": {"type": "frame", "children": [{"type": "image", "data": "A".repeat(bytes / 3 * 4)}]}});
    let junk = [
        json!(null),
        json!({}),
        json!({"root": {"type": "text", "text": "a root must be a frame"}}),
        json!({"root": {"type": "frame", "width": -1}}),
        json!({"root": {"type": "frame", "width": 1e9}}),
        json!({"root": {"type": "frame", "opacity": 2}}),
        json!({"root": {"type": "frame", "fill": "red"}}),
        json!({"root": {"type": "frame", "fill": "#1234567890"}}),
        json!({"root": {"type": "frame", "children": [{"type": "text", "text": "x", "children": [{"type": "frame"}]}]}}),
        json!({"root": {"type": "frame", "children": [{"type": "rectangle", "text": "not here"}]}}),
        json!({"root": {"type": "frame", "children": [{"type": "text", "justify": "center"}]}}),
        json!({"root": {"type": "frame", "justify": "middle"}}),
        json!({"root": {"type": "frame", "children": [{"type": "text", "text": "a\u{7}b"}]}}),
        json!({"root": {"type": "frame", "children": [{"type": "text", "text": "x".repeat(1001)}]}}),
        json!({"root": {"type": "frame", "children": [{"type": "text", "size": 0}]}}),
        json!({"root": {"type": "frame", "target": "has space"}}),
        json!({"root": {"type": "frame", "name": "x".repeat(65)}}),
        json!({"root": {"type": "frame", "children": [{"type": "image"}]}}),
        json!({"root": {"type": "frame", "children": [{"type": "video"}]}}),
        json!({"state": [1], "root": {"type": "frame"}}),
        json!({"state": {"": 1}, "root": {"type": "frame"}}),
        json!({"state": {"k": "x".repeat(MAX_STATE_BYTES)}, "root": {"type": "frame"}}),
        json!({"root": deep}),
        wide,
        image(MAX_IMAGE_BYTES + 3000),
    ];
    for j in junk {
        assert!(parse(j.clone()).is_err(), "accepted {}", j.to_string().chars().take(80).collect::<String>());
    }
    assert!(parse(image(1000)).is_ok());
    assert!(WidgetRender::parse(&"[".repeat(100_000)).is_err(), "deep JSON fails cleanly");
    assert!(WidgetRender::parse(&" ".repeat(5 * 1024 * 1024)).is_err());
}

#[test]
fn widget_render_reports_the_description_or_why_not() {
    let good = r#"{"root":{"type":"frame","children":[{"type":"text","text":"hi"}]}}"#;
    let bad = r#"{"root":{"type":"text"}}"#;
    let wat = format!(
        r#"(module
          (import "figcraft" "widget_render" (func $render (param i32 i32) (result i32)))
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          (data (i32.const 100) "{}") (data (i32.const 1000) "{}")
          (func (export "figcraft_run") (param $n i32) (result i32)
            (if (call $render (i32.const 100) (i32.const {}))
              (then (call $set_output (i32.const 5000) (call $reply_read (i32.const 5000) (i32.const 1000)))))
            (drop (call $render (i32.const 1000) (i32.const {})))
            (i32.const 0)))"#,
        bad.replace('"', "\\\""),
        good.replace('"', "\\\""),
        bad.len(),
        good.len()
    );
    let wasm = wat::parse_str(&wat).unwrap();
    let out = Instance::new(&wasm, &Limits::default()).unwrap().call("{}", &mut Quiet).unwrap();
    assert!(out.output.contains("root must be a frame"), "{}", out.output);
    assert_eq!(out.widget.unwrap().root.children[0].text, "hi");
}

#[test]
fn widgets_need_api_3() {
    let m = |api: u32| Manifest::from_value(&json!({"id": "w", "name": "W", "main": "w.wasm", "api": api, "widget": true}));
    assert!(m(2).unwrap_err().contains("API 3"));
    let ok = m(3).unwrap();
    assert!(ok.widget && ok.commands.is_empty(), "a widget-only plugin has no menu command");
    assert!(Manifest::from_value(&json!({"id": "w", "name": "W", "main": "w.wasm", "api": crate::API_VERSION + 1})).is_err());
    let v2 = Manifest::from_value(&json!({"id": "p", "name": "P", "main": "p.wasm", "api": 2})).unwrap();
    assert!(!v2.widget && v2.commands.len() == 1, "v2 manifests are unchanged");
}

#[test]
fn fields_and_menus_are_checked_and_normalised() {
    let root = json!({"type": "frame", "children": [{"type": "text", "field": "label", "text": "Hi"}]});
    let w =
        parse(json!({"root": root, "menu": [{"item": "reset"}, {"item": "c", "type": "color", "options": ["#ff0000"], "value": "ff0000"}]})).unwrap();
    assert!(w.uses_api_4());
    assert_eq!((w.menu[0].label.as_str(), w.menu[0].kind), ("reset", MenuKind::Action), "a label defaults to the item");
    assert_eq!((w.menu[1].options.clone(), w.menu[1].value.clone()), (vec!["#FF0000".to_string()], Some("#FF0000".to_string())));
    assert!(!parse(json!({"root": {"type": "frame"}})).unwrap().uses_api_4(), "API 3 descriptions are unchanged");
    let menu = |m: Value| json!({"root": {"type": "frame"}, "menu": m});
    let field = |kind: &str, name: &str| json!({"root": {"type": "frame", "children": [{"type": kind, "field": name}]}});
    let junk = [
        menu(json!(vec![json!({"item": "a"}); 9])),
        menu(json!([{"item": "a"}, {"item": "a"}])),
        menu(json!([{"item": "has space"}])),
        menu(json!([{"item": ""}])),
        menu(json!([{"item": "a", "label": "x".repeat(33)}])),
        menu(json!([{"item": "a", "label": "line\nbreak"}])),
        menu(json!([{"item": "a", "type": "slider"}])),
        menu(json!([{"item": "a", "checked": true}])),
        menu(json!([{"item": "a", "type": "color"}])),
        menu(json!([{"item": "a", "type": "color", "options": vec!["#000000"; 9]}])),
        menu(json!([{"item": "a", "type": "color", "options": ["red"]}])),
        menu(json!([{"item": "a", "type": "color", "options": ["#000000"], "value": "#FFFFFF"}])),
        menu(json!([{"item": "a", "options": ["#000000"]}])),
        menu(json!({"item": "a"})),
        field("rectangle", "label"),
        field("frame", "label"),
        field("text", "has space"),
        field("text", &"x".repeat(65)),
    ];
    for j in junk {
        assert!(parse(j.clone()).is_err(), "accepted {}", j.to_string().chars().take(100).collect::<String>());
    }
}

#[test]
fn field_values_are_cleaned_and_bounded() {
    assert_eq!(clean_field("a\r\nb\rc\td\u{7}\u{0}é").unwrap(), "a\nb\nc dé");
    assert_eq!(clean_field(&"é".repeat(MAX_FIELD_CHARS)).unwrap().chars().count(), MAX_FIELD_CHARS);
    assert!(clean_field(&"x".repeat(MAX_FIELD_CHARS + 1)).is_err());
    assert_eq!(clean_field("").unwrap(), "");
}

#[test]
fn field_settings_are_checked_and_shape_values() {
    let field = |extra: Value| {
        let mut text = json!({"type": "text", "field": "label", "text": ""});
        text.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        parse(json!({"root": {"type": "frame", "children": [text]}}))
    };
    let w = field(json!({"placeholder": "Add a label", "maxLength": 5, "singleLine": true})).unwrap();
    let o = &w.root.children[0].options;
    assert!(w.uses_api_14() && w.uses_api_4());
    assert_eq!((o.placeholder.as_str(), o.max_length, o.single_line), ("Add a label", Some(5), true));
    assert!(!field(json!({})).unwrap().uses_api_14(), "a plain field is an API 4 one");
    for (extra, why) in [
        (json!({"maxLength": 0}), "from 1 to"),
        (json!({"maxLength": MAX_FIELD_CHARS + 1}), "from 1 to"),
        (json!({"maxLength": -1}), "widget:"),
        (json!({"placeholder": "x".repeat(1001)}), "longer than"),
        (json!({"placeholder": "a\nb", "singleLine": true}), "line break"),
        (json!({"placeholder": "a\u{7}"}), "control"),
        (json!({"text": "toolong", "maxLength": 3}), "doesn't fit"),
        (json!({"text": "two\nlines", "singleLine": true}), "doesn't fit"),
    ] {
        let e = field(extra.clone()).unwrap_err();
        assert!(e.contains(why), "{extra}: {e}");
    }
    let e = parse(json!({"root": {"type": "frame", "children": [{"type": "text", "text": "x", "placeholder": "p"}]}})).unwrap_err();
    assert!(e.contains("editable fields"), "{e}");
    // Layers showing the same field share its limits; each may have its own placeholder.
    let twice = |a: Value, b: Value| {
        let layer = |o: Value| {
            let mut t = json!({"type": "text", "field": "label", "text": ""});
            t.as_object_mut().unwrap().extend(o.as_object().unwrap().clone());
            t
        };
        parse(json!({"root": {"type": "frame", "children": [layer(a), {"type": "frame", "children": [layer(b)]}]}}))
    };
    assert!(twice(json!({"maxLength": 5, "placeholder": "a"}), json!({"maxLength": 5, "placeholder": "b"})).is_ok());
    for (a, b) in [
        (json!({}), json!({"maxLength": 5})),
        (json!({"maxLength": 4}), json!({"maxLength": 5})),
        (json!({"singleLine": true}), json!({"placeholder": "p"})),
    ] {
        let e = twice(a.clone(), b.clone()).unwrap_err();
        assert!(e.contains("different"), "{a} {b}: {e}");
    }
    // Values: a single line joins lines; a limit refuses a longer value and cuts typing short.
    let one = crate::FieldOptions { single_line: true, max_length: Some(5), ..Default::default() };
    assert_eq!(one.clean("a\r\nb").unwrap(), "a b");
    assert!(one.clean("abcdef").unwrap_err().contains("longer than 5"));
    assert_eq!((one.fit("x\ny\rzzzz", 4), one.fit("abc", 0)), ("x y ".to_string(), String::new()));
    let free = crate::FieldOptions { placeholder: "p".into(), ..Default::default() };
    assert_eq!((free.fit("a\nb", 0), free.clean("a\nb").unwrap()), ("a\nb".to_string(), "a\nb".to_string()), "no limit, lines kept");
}

#[test]
fn hover_styles_are_checked_and_normalised() {
    let w = parse(json!({"root": {"type": "frame", "hover": {"opacity": 0.8}, "children": [
        {"type": "rectangle", "target": "go", "fill": "#0D99FF", "hover": {"fill": "0b7fd6", "stroke": "#000"}},
        {"type": "text", "text": "Go", "hover": {"color": "#fff"}}]}}))
    .unwrap();
    assert_eq!(w.root.hover.as_ref().and_then(|h| h.opacity), Some(0.8));
    let rect = w.root.children[0].hover.clone().unwrap();
    assert_eq!((rect.fill.as_deref(), rect.stroke.as_deref()), (Some("#0B7FD6"), Some("#000000")));
    assert_eq!(w.root.children[1].hover.as_ref().and_then(|h| h.color.as_deref()), Some("#FFFFFF"));
    for (bad, why) in [
        (json!({"type": "rectangle", "hover": {}}), "needs a fill"),
        (json!({"type": "rectangle", "hover": {"fill": "red"}}), "hex colour"),
        (json!({"type": "rectangle", "hover": {"opacity": 1.5}}), "from 0 to 1"),
        (json!({"type": "rectangle", "hover": {"color": "#fff"}}), "for text layers"),
        (json!({"type": "text", "text": "x", "hover": {"fill": "#fff"}}), "takes `color`"),
    ] {
        let e = parse(json!({"root": {"type": "frame", "children": [bad]}})).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(!w.uses_api_4(), "a hover style needs no new API: older hosts draw the layer as it is");
}

#[test]
fn lines_and_svg_are_checked() {
    let parse = |layer: Value| WidgetRender::parse(&json!({"root": {"type": "frame", "children": [layer]}}).to_string());
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>";
    assert!(parse(json!({"type": "line", "width": 40, "rotation": -90, "stroke": "#000000", "hover": {"stroke": "#FF0000"}})).unwrap().uses_api_6());
    let good = parse(json!({"type": "svg", "src": svg, "width": 8, "rotation": 180, "hover": {"opacity": 0.5}})).unwrap();
    assert!(good.uses_api_6() && !good.uses_api_4());
    assert!(!parse(json!({"type": "rectangle"})).unwrap().uses_api_6());
    for (layer, why) in [
        (json!({"type": "line", "height": 4}), "`height`"),
        (json!({"type": "line", "fill": "#000000"}), "`fill`"),
        (json!({"type": "line", "rotation": 181}), "`rotation`"),
        (json!({"type": "line", "hover": {"fill": "#000000"}}), "`fill`"),
        (json!({"type": "rectangle", "rotation": 10}), "`rotation`"),
        (json!({"type": "rectangle", "src": svg}), "`src`"),
        (json!({"type": "svg"}), "`src`"),
        (json!({"type": "svg", "src": "  "}), "`src`"),
        (json!({"type": "svg", "src": "x".repeat(MAX_IMAGE_BYTES + 1)}), "`src`"),
        (json!({"type": "svg", "src": svg, "fill": "#000000"}), "`fill`"),
        (json!({"type": "svg", "src": svg, "stroke": "#000000"}), "`stroke`"),
        (json!({"type": "svg", "src": svg, "strokeWeight": 2}), "`stroke`"),
        (json!({"type": "svg", "src": svg, "hover": {"stroke": "#000000"}}), "`stroke`"),
        (json!({"type": "svg", "src": svg, "children": [{"type": "line"}]}), "`children`"),
    ] {
        let e = parse(layer.clone()).unwrap_err();
        assert!(e.contains(why), "{layer}: {e}");
    }
}

/// A module that asks for each of `requests` with `widget_timer` and outputs the statuses, one
/// digit each.
fn timer_module(requests: &[String]) -> Vec<u8> {
    let mut data = String::new();
    let mut calls = String::new();
    let mut at = 1000;
    for (i, r) in requests.iter().enumerate() {
        data.push_str(&format!("(data (i32.const {at}) \"{}\")", r.replace('\\', "\\\\").replace('"', "\\\"")));
        calls.push_str(&format!("(i32.store8 (i32.const {i}) (i32.add (i32.const 48) (call $timer (i32.const {at}) (i32.const {}))))", r.len()));
        at += r.len() + 1;
    }
    let wat = format!(
        r#"(module
          (import "figcraft" "widget_timer" (func $timer (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 1)
          {data}
          (func (export "figcraft_run") (param $n i32) (result i32)
            {calls}
            (call $set_output (i32.const 0) (i32.const {}))
            (i32.const 0)))"#,
        requests.len()
    );
    wat::parse_str(&wat).unwrap()
}

#[test]
fn widget_timers_are_checked_kept_once_per_name_and_capped() {
    use crate::widget::{MAX_TIMER_MS, MAX_TIMERS, MIN_TIMER_MS};
    let mut requests = vec![
        json!({"name": "tick", "afterMs": 1000}).to_string(),
        // The same name replaces the first.
        json!({"name": "tick", "afterMs": 2000, "whilePresenting": true}).to_string(),
        json!({"afterMs": MIN_TIMER_MS}).to_string(),
        json!({"afterMs": MIN_TIMER_MS - 1.0}).to_string(),
        json!({"afterMs": MAX_TIMER_MS + 1.0}).to_string(),
        json!({"name": "a b", "afterMs": 1000}).to_string(),
        "not json".to_string(),
    ];
    // Two are pending: names up to the cap, and one more.
    requests.extend((0..MAX_TIMERS - 1).map(|i| json!({"name": format!("t{i}"), "afterMs": 500}).to_string()));
    let wasm = timer_module(&requests);
    let out = Instance::new(&wasm, &Limits::default()).unwrap().call("{}", &mut Quiet).unwrap();
    let expected = format!("0001111{}1", "0".repeat(MAX_TIMERS - 2));
    assert_eq!(out.output, expected, "valid, replaced, valid; four refused; then names until the cap");
    assert_eq!(out.timers.len(), MAX_TIMERS);
    let tick = out.timers.iter().find(|t| t.name == "tick").unwrap();
    assert!(tick.after_ms > 1000.0 && tick.while_presenting, "the later request with a name wins");
    assert!(out.timers.iter().any(|t| t.name == "timer" && !t.while_presenting), "a timer without a name gets one");
}

#[test]
fn a_description_of_countless_empty_objects_is_refused_before_it_is_built() {
    // Well within the byte limit, and a million objects.
    let kids = vec!["{}"; 500_000].join(",");
    let text = format!("{{\"root\":{{\"type\":\"frame\",\"children\":[{kids}]}}}}");
    assert!(text.len() < crate::widget::MAX_WIDGET_BYTES);
    let e = WidgetRender::parse(&text).unwrap_err();
    assert!(e.contains("objects, lists and values"), "{e}");
    // So is a state of countless numbers (and an unknown key holding them), which the state's own
    // limit would only refuse after every one was built.
    let zeros = vec!["0"; 500_000].join(",");
    for key in ["state\":{\"a", "root\":{\"type\":\"frame\"},\"other"] {
        let e = WidgetRender::parse(&format!("{{\"{key}\":[{zeros}]}}")).unwrap_err();
        assert!(e.contains("objects, lists and values"), "{e}");
    }
    // Brackets and commas inside strings are text, not structure.
    assert_eq!(crate::widget::brackets(r#"{"a":"[[[{{{\"[,,","b":[1]}"#), 3);
}
