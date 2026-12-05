//! Saved pens for board ink (#2641): `tool.pens` keeps up to three Marker or Highlighter inks with
//! the preferences and brings one back, tool and all, in one step.

use serde_json::{Value, json};

use crate::Session;
use crate::board_tests::board;
use crate::prefs::Prefs;

fn pens(s: &mut Session, p: Value) -> Value {
    s.execute("tool.pens", &p).unwrap()
}

/// The board ink drawn by the tool now, through the pointer.
fn draw(s: &mut Session, y: f64) -> figcraft_doc::Node {
    use crate::tools::{PointerEvent, PointerKind};
    for (k, x) in [(PointerKind::Down, 0.0), (PointerKind::Move, 100.0), (PointerKind::Up, 200.0)] {
        s.pointer(&PointerEvent::at(k, x, y, 1.0)).unwrap();
    }
    s.doc().unwrap().nodes().filter(|n| n.board == Some(figcraft_doc::BoardItem::Ink)).max_by_key(|n| n.id).cloned().unwrap()
}

#[test]
fn a_saved_pen_brings_back_its_tool_and_ink() {
    let mut s = board();
    s.execute("tool.ink", &json!({"tool": "highlighter", "color": "green", "weight": 32})).unwrap();
    s.execute("tool.highlighter", &json!({})).unwrap();
    let r = pens(&mut s, json!({"save": true}));
    assert_eq!((r["pens"][0]["tool"].as_str(), r["active"].as_i64()), (Some("highlighter"), Some(1)));

    // Another tool and another ink: the pen is no longer the one in hand.
    s.execute("tool.ink", &json!({"tool": "highlighter", "color": "red", "weight": 8})).unwrap();
    s.execute("tool.marker", &json!({})).unwrap();
    let plain = draw(&mut s, 0.0);
    assert!(pens(&mut s, json!({}))["active"].is_null());

    let r = pens(&mut s, json!({"use": 1}));
    assert_eq!((s.tool.tool, r["active"].as_i64()), (crate::tools::ToolId::Highlighter, Some(1)));
    let inked = draw(&mut s, 100.0);
    let hex = |n: &figcraft_doc::Node| n.strokes.first().and_then(|p| p.solid_color()).map(|c| c.to_hex());
    assert_eq!(hex(&inked).map(|h| format!("#{h}").to_lowercase()), r["pens"][0]["color"].as_str().map(str::to_lowercase));
    assert!(inked.stroke.weight > plain.stroke.weight, "the pen's width, not the marker's");
    assert!(s.prefs_unsaved, "pens are kept with the preferences");
}

#[test]
fn three_pens_at_most_saved_over_or_removed_by_slot() {
    let mut s = board();
    s.execute("tool.marker", &json!({})).unwrap();
    for c in ["red", "blue", "green"] {
        s.execute("tool.ink", &json!({"color": c})).unwrap();
        pens(&mut s, json!({"save": true}));
    }
    // The same ink again adds nothing; a fourth one is refused until one goes or is saved over.
    assert_eq!(pens(&mut s, json!({"save": true}))["pens"].as_array().map(Vec::len), Some(3));
    s.execute("tool.ink", &json!({"color": "violet"})).unwrap();
    assert!(s.execute("tool.pens", &json!({"save": true})).is_err());
    let r = pens(&mut s, json!({"save": 2}));
    assert_eq!((r["pens"].as_array().map(Vec::len), r["active"].as_i64()), (Some(3), Some(2)));
    // The violet ink is pen 2 now: saving it over pen 3 too would make two slots alike.
    assert!(s.execute("tool.pens", &json!({"save": 3})).is_err(), "no duplicate pens");

    let r = pens(&mut s, json!({"remove": 1}));
    let slots: Vec<_> = r["pens"].as_array().unwrap().iter().map(|p| p["slot"].as_i64()).collect();
    assert_eq!(slots, [Some(1), Some(2)], "the others move up");
    assert_eq!(r["active"].as_i64(), Some(1), "the violet pen, now first");
    assert!(s.execute("tool.pens", &json!({"use": 3})).is_err(), "an empty slot");
}

#[test]
fn bad_requests_are_refused_and_design_files_save_no_pens() {
    let mut s = board();
    s.execute("tool.marker", &json!({})).unwrap();
    for bad in [
        json!({"use": 0}),
        json!({"remove": 4}),
        json!({"use": 1.5}),
        json!({"save": 2}),
        json!({"save": true, "remove": 1}),
        json!({"tool": "marker"}),
        json!({"save": true, "tool": "pencil"}),
    ] {
        assert!(s.execute("tool.pens", &bad).is_err(), "{bad}");
    }
    let mut design = Session::new();
    design.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    assert!(design.execute("tool.pens", &json!({"save": true})).is_err());
    assert!(design.execute("tool.pens", &json!({})).is_ok(), "listing them works anywhere");
}

/// Pens outlive the app; a hand-edited settings file loses only what it broke.
#[test]
fn pens_survive_a_restart_and_bad_entries_are_dropped() {
    let mut s = board();
    s.execute("tool.ink", &json!({"tool": "marker", "color": "blue", "weight": 8})).unwrap();
    pens(&mut s, json!({"save": true, "tool": "marker"}));
    let back: Prefs = serde_json::from_str(&serde_json::to_string(&s.prefs).unwrap()).unwrap();
    assert_eq!(back.ink_pens, s.prefs.ink_pens);

    let mut raw = serde_json::to_value(&s.prefs).unwrap();
    let pen = raw["ink_pens"][0].clone();
    let mut wide = pen.clone();
    wide["weight"] = json!(5000);
    raw["ink_pens"] = json!([pen, "a pen", {"highlighter": true}, wide, pen, pen]);
    raw["nudge_big"] = json!(25);
    let back: Prefs = serde_json::from_value(raw).unwrap();
    assert_eq!(back.nudge_big, 25.0, "the other preferences are kept");
    assert_eq!(back.ink_pens.len(), crate::board::MAX_PENS);
    assert!(back.ink_pens.iter().all(|p| crate::board::INK_WEIGHTS.contains(&p.weight)));
}
