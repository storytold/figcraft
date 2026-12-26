//! `diff`: two files' counts by kind, and an exit status a CI job can test (#2384).

use std::process::Command;

use figcraft_doc::proto::{Action, Easing, Interaction, Transition, Trigger};
use figcraft_doc::{Document, NodeKind};

fn bin() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_figcraft-cli"));
    command.env("CRAFT_FLAGS", "-AI-MCP");
    command
}

/// A page with two frames, the first linking to the second.
fn prototype() -> Document {
    let mut doc = Document::new("Prototype");
    let page = doc.first_page().unwrap();
    let home = doc.create(page, NodeKind::Frame, "Home", 0.0, 0.0, 40.0, 40.0).unwrap();
    let dest = doc.create(page, NodeKind::Frame, "Next", 60.0, 0.0, 40.0, 40.0).unwrap();
    doc.node_mut(home).unwrap().interactions.push(Interaction {
        trigger: Trigger::OnClick,
        actions: vec![Action::Navigate { dest, preserve_scroll: false }],
        transition: Transition::Instant,
        duration_ms: 0,
        easing: Easing::Linear,
        delay_ms: 0,
        bound: Default::default(),
    });
    doc
}

#[test]
fn same_files_pass_and_a_lost_interaction_fails_with_both_counts() {
    let d = std::env::temp_dir().join(format!("figcraft-cli-test-{}-diff", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut doc = prototype();
    let (a, b) = (d.join("a.figcraft"), d.join("b.figcraft"));
    std::fs::write(&a, figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
    std::fs::write(&b, figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
    let same = bin().arg("diff").arg(&a).arg(&b).output().unwrap();
    assert!(same.status.success(), "{}", String::from_utf8_lossy(&same.stderr));
    assert!(String::from_utf8_lossy(&same.stdout).starts_with("same counts"));
    let home = doc.nodes().find(|n| !n.interactions.is_empty()).map(|n| n.id).unwrap();
    doc.node_mut(home).unwrap().interactions.clear();
    std::fs::write(&b, figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
    let lost = bin().arg("diff").arg(&a).arg(&b).output().unwrap();
    assert_eq!(lost.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&lost.stdout).contains("interactions: 1 → 0 (-1)"));
    let json = bin().args(["diff", "--json"]).arg(&a).arg(&b).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!((v["same"].as_bool(), v["changed"].as_object().map(|c| c.len())), (Some(false), Some(2)));
    assert_eq!(v["changed"]["prototypeActions"], serde_json::json!({"a": 1, "b": 0}));
    assert_eq!(v["changed"]["interactions"], serde_json::json!({"a": 1, "b": 0}));
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn diff_finds_losses_inside_unchanged_layers_paints_styles_and_interactions() {
    use figcraft_doc::color::{ImageScaleMode, Paint, PaintKind};
    use figcraft_doc::proto::ConditionalBlock;
    use figcraft_doc::{Style, StyleKind, TextData};

    // Build both documents here. Each has the same layers and a conditional with one branch.
    let design = |full: bool| {
        let mut doc = prototype();
        let home = doc.nodes().find(|n| !n.interactions.is_empty()).unwrap().id;
        let frame = doc.node_mut(home).unwrap();
        let mut actions = vec![Action::Back];
        if full {
            actions.push(Action::CloseOverlay);
        }
        frame.interactions[0].actions.push(Action::Conditional { blocks: vec![ConditionalBlock { condition: None, actions }] });
        let mut paint = Paint::image("photo", ImageScaleMode::Fill);
        if let PaintKind::Image(image) = &mut paint.kind {
            image.filters.exposure = 0.3;
            if full {
                image.filters.contrast = 0.1;
            }
        }
        frame.fills.push(paint);
        let mut text = TextData::new("One two");
        let mut paragraph = Box::<figcraft_doc::ParagraphStyle>::default();
        if full {
            text.restyle(0, 3, |s| s.style_id = Some("title".into()));
            text.features.insert("liga".into(), false);
            paragraph.features.insert("tnum".into(), true);
        }
        doc.styles.push(Style {
            id: "title".into(),
            name: "Title".into(),
            description: String::new(),
            kind: StyleKind::Text { style: Default::default(), paragraph },
            bound: Default::default(),
        });
        doc.create(home, NodeKind::Text(text.into()), "Label", 0.0, 0.0, 40.0, 20.0).unwrap();
        figcraft_format::save_bytes(&doc, None).unwrap()
    };

    let dir = std::env::temp_dir().join(format!("figcraft-cli-test-{}-nested-diff", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("full.figcraft"), dir.join("lossy.figcraft"));
    std::fs::write(&a, design(true)).unwrap();
    std::fs::write(&b, design(false)).unwrap();
    let out = bin().args(["diff", "--json"]).arg(a).arg(b).output().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["changed"],
        serde_json::json!({
            "prototypeActions": {"a": 4, "b": 3},
            "imageAdjustments": {"a": 2, "b": 1},
            "textRangeStyleLinks": {"a": 1, "b": 0},
            "openTypeFeatures": {"a": 2, "b": 0}
        })
    );
}
