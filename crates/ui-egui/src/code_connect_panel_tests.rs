//! The Inspect tab's Connect to code section, driven headless: a raw template link has no import
//! line, so it shows no Import path field and its name takes the whole row (#2424).

use egui::accesskit::Node;
use figcraft_engine::Session;
use figcraft_engine::codegen::CodeLang;
use serde_json::json;

use crate::component_swap_default_tests::tree;
use crate::layers_drag_tests::Ui;

/// The Connect to code fields shown for a component connected in `lang`: (has an Import path
/// field, the Component name field's width).
fn fields(lang: CodeLang) -> (bool, f64) {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "name": "Card"})).unwrap();
    let c = s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    s.execute("codeConnect.set", &json!({"id": c["id"], "language": lang.id(), "name": "Card", "template": "<Card />"})).unwrap();
    s.execute("select.set", &json!({"ids": [c["id"]]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let index = CodeLang::ALL.iter().position(|l| *l == lang).unwrap();
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("inspect_lang"), index));
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    let named = |name: &str| nodes.iter().find(|n: &&Node| n.label() == Some(name) && n.bounds().is_some()).cloned();
    let name = named("Component name").expect("the Component name field");
    let b = name.bounds().unwrap();
    (named("Import path").is_some(), b.x1 - b.x0)
}

fn choose_generator(module: &str) -> (Ui, serde_json::Value) {
    use crate::component_swap_default_tests::{centre, click};
    use base64::Engine as _;
    let wasm = wat::parse_str(module).unwrap();
    let manifest = include_str!("../../../plugins/examples/export-names/figcraft-plugin.json");
    let mut s = Session::new();
    s.execute("plugin.import", &json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(wasm)})).unwrap();
    let frame = |s: &mut Session, name| s.execute("frame.create", &json!({"name":name,"x":0,"y":0,"width":100,"height":100})).unwrap()["id"].clone();
    let first = frame(&mut s, "Card");
    let next = frame(&mut s, "Hero");
    s.execute("select.set", &json!({"ids":[first]})).unwrap();
    let mut u = Ui::new(s);
    u.screen.y = 2400.0;
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    let dropdown = nodes.iter().find(|n| n.value() == Some("CSS") && n.bounds().is_some()).unwrap();
    click(&mut u, centre(dropdown));
    let nodes = tree(&mut u);
    let item = nodes.iter().find(|n| n.label() == Some("Rust") && n.bounds().is_some()).unwrap();
    click(&mut u, centre(item));
    assert_eq!(u.app.ui.dev.code_plugin.as_deref(), Some("org.figcraft.examples.export-names"));
    (u, next)
}

fn shows(nodes: &[Node], text: &str) -> bool {
    nodes.iter().any(|n| [n.label(), n.value()].into_iter().flatten().any(|s| s.contains(text)))
}

fn wait_for_snippet(u: &mut Ui, text: &str) -> Vec<Node> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let nodes = tree(u);
        if shows(&nodes, text) {
            return nodes;
        }
        assert!(std::time::Instant::now() < until, "missing {text}");
        std::thread::yield_now();
    }
}

#[test]
fn codegen_menu_replaces_the_visible_snippet_when_selection_changes() {
    // Find one of the two frame names in the input, then emit its matching snippet.
    let (mut u, next) = choose_generator(
        r#"(module
        (import "figcraft" "reply_read" (func $read (param i32 i32) (result i32)))
        (import "figcraft" "set_output" (func $out (param i32 i32)))
        (memory (export "memory") 1)
        (data (i32.const 0) "\"code(Card)\"")
        (data (i32.const 32) "\"code(Hero)\"")
        (func (export "figcraft_run") (param $len i32) (result i32) (local $i i32) (local $name i32)
            (drop (call $read (i32.const 128) (local.get $len)))
            (loop $scan
                (local.set $name (i32.load offset=128 (local.get $i)))
                (if (i32.eq (local.get $name) (i32.load (i32.const 6)))
                    (then (call $out (i32.const 0) (i32.const 12)) (return (i32.const 0))))
                (if (i32.eq (local.get $name) (i32.load (i32.const 38)))
                    (then (call $out (i32.const 32) (i32.const 12)) (return (i32.const 0))))
                (local.set $i (i32.add (local.get $i) (i32.const 1)))
                (br_if $scan (i32.lt_u (local.get $i) (local.get $len))))
            (i32.const 1)))"#,
    );
    wait_for_snippet(&mut u, "code(Card)");
    u.app.session.execute("select.set", &json!({"ids":[next]})).unwrap();
    assert!(!shows(&tree(&mut u), "code(Card)"));
    assert!(!shows(&wait_for_snippet(&mut u, "code(Hero)"), "code(Card)"));
}

#[test]
fn codegen_menu_selects_a_generator_and_shows_its_trap() {
    let (mut u, _) = choose_generator(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) unreachable))"#);
    let nodes = wait_for_snippet(&mut u, "the plugin crashed");
    assert!(!nodes.iter().any(|n| n.label() == Some("Copy Rust")));
    // A cached failure keeps the same live-region identity and label on subsequent frames.
    let live_error = |u: &mut Ui| {
        let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
        let mut errors = update.nodes.iter().filter(|(_, n)| {
            n.role() == egui::accesskit::Role::Status
                && n.live() == Some(egui::accesskit::Live::Polite)
                && n.label().is_some_and(|s| s.contains("the plugin crashed"))
        });
        let (id, n) = errors.next().expect("polite generator error");
        assert!(errors.next().is_none());
        (*id, n.label().unwrap().to_owned())
    };
    assert_eq!(live_error(&mut u), live_error(&mut u));
}

#[test]
fn codegen_preview_bounds_large_output_and_errors() {
    use crate::component_swap_default_tests::{centre, click};
    use crate::live_tests::{flat, texts};

    struct Clipboard(String);
    impl crate::Services for Clipboard {
        fn clipboard_set_text(&mut self, text: &str) {
            self.0 = text.to_owned();
        }
        fn clipboard_get_text(&mut self) -> Option<String> {
            Some(self.0.clone())
        }
    }
    let text = format!("start{}hidden suffix", "界".repeat(3000));
    for status in [0, 1] {
        let output = if status == 0 { json!(text).to_string() } else { text.clone() };
        let module = format!(
            r#"(module
            (import "figcraft" "set_output" (func $out (param i32 i32)))
            (memory (export "memory") 1)
            (data (i32.const 0) "{}")
            (func (export "figcraft_run") (param i32) (result i32)
                (call $out (i32.const 0) (i32.const {})) (i32.const {status})))"#,
            output.replace('"', "\\\""),
            output.len()
        );
        let (mut u, _) = choose_generator(&module);
        u.screen.y = 12000.0;
        let nodes = wait_for_snippet(&mut u, "start界");
        assert!(!shows(&nodes, "hidden suffix"));
        // AccessKit splits wrapped labels into lines. Check the complete text laid out for painting.
        let painted = texts(&flat(&u.frame_output(vec![]).shapes));
        let (shown, _, _) = painted.iter().find(|(s, _, _)| s.contains("start界")).unwrap();
        assert!(shown.ends_with('…'));
        assert!(shown.len() <= if status == 0 { 8195 } else { 1027 });
        if status == 0 {
            u.app.services = Box::new(Clipboard(String::new()));
            click(&mut u, centre(nodes.iter().find(|n| n.label() == Some("Copy Rust")).unwrap()));
            assert_eq!(u.app.services.clipboard_get_text().as_ref(), Some(&text));
            let reply = u.app.session.execute("inspect.code", &json!({"language":"Rust"})).unwrap();
            assert_eq!(reply["code"], text);
        }
    }
}

#[test]
fn a_raw_link_has_no_import_path_and_a_wider_name() {
    let (react_import, react_name) = fields(CodeLang::React);
    let (raw_import, raw_name) = fields(CodeLang::Raw);
    assert!(react_import, "React has an import path");
    assert!(!raw_import, "a raw template has none");
    assert!(raw_name > react_name, "the name takes the row: {raw_name} > {react_name}");
}
