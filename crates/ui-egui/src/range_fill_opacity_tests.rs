//! The Fill row of a character range selected in a text: its opacity field sets the range's first
//! paint's opacity (`text.style {textFills}`), keeping the paint's colour, blend, visibility and
//! export setting and the rest of the text's fills, in one undo step, and shows Mixed while the
//! range's first paints differ.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Pos2, pos2};
use figcraft_color::{BlendMode, Paint};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// "Hello world", "Hello" red under Multiply and kept out of exports, " world" the layer's own
/// fill; characters `start..end` selected in its editing session.
fn edited_text(start: usize, end: usize) -> (Ui, NodeId) {
    let mut s = Session::new();
    let t = NodeId(s.execute("text.create", &json!({"text": "Hello world", "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    let red = json!({"type": "solid", "color": "#FF0000", "blend": "multiply", "showInExport": false});
    s.execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": [red]})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    figcraft_engine::textedit::begin(&mut s, t, Some(start), false).unwrap();
    s.ds_mut().unwrap().text_edit.as_mut().unwrap().caret = end;
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, t)
}

/// The first paint character `i` of text `t` paints with.
fn paint_at(u: &Ui, t: NodeId, i: usize) -> Paint {
    crate::colorpicker::range_fills(u.app.session.doc().unwrap(), t, i).unwrap().remove(0)
}

/// The Fill row's opacity field: its centre and what it shows. It is the Opacity field on the
/// row of the Fill swatch (the layer's own Opacity field is above it).
fn range_opacity(u: &mut Ui) -> (Pos2, String) {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let centre = |n: &egui::accesskit::Node| n.bounds().map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    let swatch = nodes.iter().find_map(|(_, n)| (n.label() == Some("Edit colour")).then(|| centre(n)).flatten()).expect("the Fill swatch");
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::SpinButton && n.label() == Some("Opacity"))
        .find_map(|n| centre(n).filter(|p| (p.y - swatch.y).abs() < 4.0).map(|p| (p, n.value().unwrap_or_default().to_string())))
        .expect("an opacity field on the Fill row")
}

fn type_opacity(u: &mut Ui, text: &str) {
    let (p, _) = range_opacity(u);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    u.frame(vec![Event::Text(text.into())]);
    let key = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![key(true), key(false)]);
    u.frame(vec![]);
}

#[test]
fn typing_an_opacity_sets_only_the_selected_characters_first_paint_in_one_undo_step() {
    let (mut u, t) = edited_text(1, 4);
    let before: Vec<Paint> = (0..11).map(|i| paint_at(&u, t, i)).collect();
    let steps = u.app.session.undo_depth().0;
    type_opacity(&mut u, "50");
    for (i, was) in before.iter().enumerate() {
        let now = paint_at(&u, t, i);
        if (1..4).contains(&i) {
            assert!((now.opacity - 0.5).abs() < 1e-6, "character {i} is half-transparent: {now:?}");
            assert_eq!(Paint { opacity: was.opacity, ..now.clone() }, *was, "character {i} keeps all but its opacity");
        } else {
            assert_eq!(now, *was, "character {i} outside the range is unchanged");
        }
    }
    assert_eq!(paint_at(&u, t, 1).blend, BlendMode::Multiply);
    assert!(!paint_at(&u, t, 1).show_in_export);
    assert_eq!(range_opacity(&mut u).1, "50%");
    // The editing session is the step: leaving it records one, and one undo takes it back.
    figcraft_engine::textedit::end(&mut u.app.session).unwrap();
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    let after: Vec<Paint> = (0..11).map(|i| paint_at(&u, t, i)).collect();
    assert_eq!(after, before, "undo restores every character");
}

#[test]
fn a_range_over_fills_that_differ_shows_mixed_and_a_typed_opacity_keeps_each_colour() {
    // "lo wo": red characters and characters with the layer's fill.
    let (mut u, t) = edited_text(3, 8);
    let (red, layer) = (paint_at(&u, t, 3), paint_at(&u, t, 6));
    assert_ne!(red, layer);
    // Both first paints are opaque: the field shows their shared value.
    assert_eq!(range_opacity(&mut u).1, "100%");
    u.app
        .session
        .execute("text.style", &json!({"id": t, "start": 0, "end": 5, "textFills": [{"type": "solid", "color": "#FF0000", "opacity": 0.25}]}))
        .unwrap();
    assert_ne!(range_opacity(&mut u).1, "100%", "first paints that differ show no single value");
    let red = paint_at(&u, t, 3);
    type_opacity(&mut u, "50");
    for (i, was) in [(3, &red), (4, &red), (6, &layer), (7, &layer)] {
        let now = paint_at(&u, t, i);
        assert!((now.opacity - 0.5).abs() < 1e-6, "character {i}: {now:?}");
        assert_eq!(now.kind, was.kind, "character {i} keeps its colour");
    }
    assert_eq!(paint_at(&u, t, 2), red, "before the range: unchanged");
    assert_eq!(paint_at(&u, t, 8), layer, "after the range: unchanged");
    assert_eq!(range_opacity(&mut u).1, "50%");
}

#[test]
fn scrubbing_the_opacity_is_live_and_one_undo_step_with_the_editing_session() {
    let (mut u, t) = edited_text(0, 5);
    let (before, rest) = (paint_at(&u, t, 0), paint_at(&u, t, 6));
    let steps = u.app.session.undo_depth().0;
    // The field's scrub handle is the strip at its left edge.
    let (centre, _) = range_opacity(&mut u);
    let from = pos2(centre.x - 22.0, centre.y);
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(true, from)]);
    let mut seen = Vec::new();
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(pos2(from.x - 6.0 * k as f32, from.y))]);
        seen.push(paint_at(&u, t, 0).opacity);
    }
    let to = pos2(from.x - 60.0, from.y);
    u.frame(vec![Event::PointerMoved(to), press(false, to)]);
    u.frame(vec![]);
    let after = paint_at(&u, t, 0);
    assert!(seen.iter().any(|o| *o < before.opacity), "the range changes while the drag goes on: {seen:?}");
    assert!(after.opacity < before.opacity, "{after:?}");
    assert_eq!(after.kind, before.kind, "the colour stays");
    assert_eq!(paint_at(&u, t, 6), rest, "outside the range: unchanged");
    assert_eq!(u.app.session.undo_depth().0, steps, "no step of its own while the text is edited");
    figcraft_engine::textedit::end(&mut u.app.session).unwrap();
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "one undo step");
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(paint_at(&u, t, 0), before, "undo restores the range");
}
