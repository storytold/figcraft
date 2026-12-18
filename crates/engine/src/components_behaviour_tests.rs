//! Components and variants behaviour suite: each documented rule of instances, overrides, variants,
//! swaps, detach / reset / push and resizing is a table row with a one-line derivation. Where the
//! documentation is silent the row says so and pins today's behaviour. Nested instance overrides
//! are covered in `nested_override_tests`, slots in `components_tests`, accepting library updates
//! with overrides kept in `library_tests` and `components_scale_tests`.

use serde_json::{Value, json};

use crate::Session;
use crate::automation::params::id_of;
use crate::components::tests::{chars, copy_of, ex, fill, healthy, idv, kids, node};
use figcraft_doc::*;

/// The card: a 200×100 component with a "Bg" rectangle, a "Title" text and a "Row" auto layout
/// frame (padding 4, gap 2) holding a "Chip" rectangle; and one instance of it.
struct Kit {
    card: NodeId,
    bg: NodeId,
    title: NodeId,
    row: NodeId,
    chip: NodeId,
    inst: NodeId,
}

#[derive(Clone, Copy, Debug)]
enum Layer {
    Root,
    Bg,
    Title,
    Row,
    Chip,
}

impl Kit {
    fn main(&self, l: Layer) -> NodeId {
        match l {
            Layer::Root => self.card,
            Layer::Bg => self.bg,
            Layer::Title => self.title,
            Layer::Row => self.row,
            Layer::Chip => self.chip,
        }
    }

    /// The instance's copy of main layer `l`.
    fn copy(&self, s: &Session, l: Layer) -> NodeId {
        match l {
            Layer::Root => self.inst,
            _ => copy_of(s, self.inst, self.main(l)),
        }
    }
}

fn kit(s: &mut Session) -> Kit {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": "Card"})));
    let bg =
        idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 200, "height": 100, "parent": f, "props": {"name": "Bg", "fill": "#eeeeee"}})));
    let title = idv(&ex(s, "text.create", json!({"text": "Hello", "x": 10, "y": 10, "parent": f, "props": {"name": "Title"}})));
    let row = idv(&ex(s, "frame.create", json!({"x": 10, "y": 50, "width": 120, "height": 30, "parent": f, "name": "Row"})));
    ex(s, "node.set", json!({"id": row, "props": {"layout": "horizontal", "padding": 4, "gap": 2}}));
    let chip = idv(&ex(
        s,
        "shape.rectangle",
        json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": row, "props": {"name": "Chip", "fill": "#333333"}}),
    ));
    let card = idv(&ex(s, "component.create", json!({"ids": [f]})));
    let inst = idv(&ex(s, "instance.create", json!({"component": card, "x": 300, "y": 0})));
    Kit { card, bg, title, row, chip, inst }
}

fn undo_len(s: &Session) -> usize {
    s.ds().unwrap().history.undo.len()
}

fn component_of(s: &Session, id: NodeId) -> NodeId {
    match node(s, id).kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("{id} is not an instance"),
    }
}

fn text(n: &Node) -> &TextData {
    n.kind.text().unwrap()
}

#[test]
fn copying_a_main_component_pastes_a_linked_instance() {
    for command in ["edit.paste", "edit.pasteOver", "edit.pasteReplace"] {
        let mut s = Session::new();
        let k = kit(&mut s);
        ex(&mut s, "select.set", json!({"ids": [k.card]}));
        ex(&mut s, "edit.copy", json!({}));
        if command != "edit.paste" {
            ex(&mut s, "select.set", json!({"ids": [k.inst]}));
        }
        let before = undo_len(&s);
        let pasted = crate::params::id_of(&ex(&mut s, command, json!({}))["ids"][0]).unwrap();
        assert_eq!(component_of(&s, pasted), k.card, "{command}");
        assert_eq!(node(&s, pasted).parent, Some(s.page().unwrap()));
        assert_eq!(node(&s, pasted).source, Some(k.card));
        assert_eq!(undo_len(&s), before + 1);
        ex(&mut s, "edit.undo", json!({}));
        assert!(s.doc().unwrap().node(pasted).is_none());
        ex(&mut s, "edit.redo", json!({}));
        assert_eq!(component_of(&s, pasted), k.card);
        ex(&mut s, "node.set", json!({"id": k.title, "props": {"characters": "Updated"}}));
        assert_eq!(chars(&s, copy_of(&s, pasted, k.title)), "Updated");
        healthy(&s);
    }
}

#[test]
fn copying_a_variant_pastes_an_instance_but_copying_its_set_keeps_the_components() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    ex(&mut s, "select.set", json!({"ids": [hover]}));
    ex(&mut s, "edit.copy", json!({}));
    ex(&mut s, "select.set", json!({"ids": []}));
    let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    assert_eq!(component_of(&s, pasted), hover);
    assert_eq!(node(&s, pasted).name, node(&s, set).name);
    let NodeKind::Instance { props, .. } = &node(&s, pasted).kind else { panic!("pasted variant is not an instance") };
    assert_eq!(chars(&s, layer(&s, pasted, "Label").unwrap()), "Hover");
    assert_eq!(props["Show dot"], true);
    assert_eq!(node(&s, pasted).parent, Some(s.page().unwrap()));

    ex(&mut s, "select.set", json!({"ids": [set]}));
    ex(&mut s, "edit.copy", json!({}));
    let copied_set = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    assert!(matches!(node(&s, copied_set).kind, NodeKind::ComponentSet { .. }));
    assert_eq!(node(&s, copied_set).parent, Some(s.page().unwrap()));
    assert_eq!(kids(&s, copied_set).len(), 2);
    for variant in kids(&s, copied_set) {
        assert!(matches!(node(&s, variant).kind, NodeKind::Component { .. }));
        assert!(!kids(&s, set).contains(&variant));
    }
    healthy(&s);
}

#[test]
fn cut_components_and_components_copied_to_another_file_remain_components() {
    for (copy, undo_cut, new_file) in [("edit.cut", false, false), ("edit.cut", true, false), ("edit.copy", false, true)] {
        let mut s = Session::new();
        let k = kit(&mut s);
        ex(&mut s, copy, json!({"ids": [k.card]}));
        if undo_cut {
            ex(&mut s, "edit.undo", json!({}));
        }
        if new_file {
            ex(&mut s, "file.new", json!({}));
        }
        let page = s.page().unwrap();
        let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({"parent": page}))["ids"][0]).unwrap();
        assert!(matches!(node(&s, pasted).kind, NodeKind::Component { .. }), "{copy}, undo={undo_cut}, new_file={new_file}");
        assert_eq!(kids(&s, pasted).len(), 3);
        healthy(&s);
    }
}

#[test]
fn copying_a_component_does_not_link_to_an_id_reused_after_undo() {
    let mut s = Session::new();
    let frame = idv(&ex(&mut s, "frame.create", json!({"width": 120, "height": 60, "name": "Copied main"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [frame]})));
    ex(&mut s, "edit.copy", json!({"ids": [main]}));
    s.undo().unwrap();
    s.undo().unwrap();
    let other = idv(&ex(&mut s, "frame.create", json!({"width": 300, "height": 200, "name": "Unrelated main"})));
    ex(&mut s, "component.create", json!({"ids": [other]}));
    assert_eq!(other, main, "undo makes the original id available again");
    let page = s.page().unwrap();
    let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({"parent": page}))["ids"][0]).unwrap();
    assert_eq!(node(&s, pasted).name, "Copied main");
    assert_eq!((node(&s, pasted).width, node(&s, pasted).height), (120.0, 60.0));
    assert!(matches!(node(&s, pasted).kind, NodeKind::Component { .. }));
    healthy(&s);
}

#[test]
fn pasted_component_instances_keep_the_copied_transform_in_the_target_frame() {
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "node.set", json!({"id": k.card, "props": {"rotation": 30}}));
    let original = s.doc().unwrap().world_transform(k.card);
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": -100, "y": -100, "width": 1000, "height": 1000})));
    ex(&mut s, "edit.copy", json!({"ids": [k.card]}));
    let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({"parent": frame}))["ids"][0]).unwrap();
    assert_eq!(component_of(&s, pasted), k.card);
    for (actual, expected) in s.doc().unwrap().world_transform(pasted).as_coeffs().into_iter().zip(original.as_coeffs()) {
        assert!((actual - expected).abs() < 1e-9);
    }
    assert_eq!(node(&s, pasted).parent, Some(frame));
    let before = s.doc().unwrap().clone();
    assert!(s.execute("edit.paste", &json!({"parent": k.card})).is_err());
    assert_eq!(s.doc().unwrap(), &before, "pasting into the main is refused atomically");
    healthy(&s);
}

#[test]
fn duplicating_a_main_component_makes_a_linked_instance() {
    for rename in [false, true] {
        let mut s = Session::new();
        ex(&mut s, "pref.renameDuplicates", json!({"on": rename}));
        let k = kit(&mut s);
        let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 50, "height": 50, "props": {"name": "Box"}})));
        let before = s.doc().unwrap().clone();
        let out = ex(&mut s, "edit.duplicate", json!({"ids": [k.card, rect]}));
        let ids: Vec<NodeId> = out["ids"].as_array().unwrap().iter().filter_map(crate::params::id_of).collect();
        assert_eq!(s.selection(), ids);
        let copy = *ids.iter().find(|i| matches!(node(&s, **i).kind, NodeKind::Instance { .. })).expect("the main's copy is an instance");
        assert_eq!(component_of(&s, copy), k.card);
        assert_eq!(node(&s, copy).name, "Card", "instances keep their default name (rename={rename})");
        assert_eq!(node(&s, copy).parent, Some(s.page().unwrap()));
        let (b, c) = (s.doc().unwrap().world_bounds(k.card).unwrap(), s.doc().unwrap().world_bounds(copy).unwrap());
        assert_eq!((c.x0, c.y0, c.width(), c.height()), (b.x1 + 100.0, b.y0, b.width(), b.height()), "a top-level frame's offset");
        let other = *ids.iter().find(|i| **i != copy).unwrap();
        assert!(matches!(node(&s, other).kind, NodeKind::Rectangle), "other layers are still copied");
        ex(&mut s, "node.set", json!({"id": k.title, "props": {"characters": "Updated"}}));
        assert_eq!(chars(&s, copy_of(&s, copy, k.title)), "Updated", "the instance follows its main");
        ex(&mut s, "edit.undo", json!({}));
        ex(&mut s, "edit.undo", json!({}));
        assert_eq!(*s.doc().unwrap(), before, "undo restores exactly");
        healthy(&s);
    }
}

#[test]
fn alt_dragging_a_main_component_copies_an_instance() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100, "name": "Tile"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let ev = |kind, x| PointerEvent { alt: true, ..PointerEvent::at(kind, x, 50.0, 1.0) };
    s.pointer(&ev(PointerKind::Down, 50.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, 150.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, 250.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, 250.0)).unwrap();
    let [copy] = s.selection()[..] else { panic!("one copy selected") };
    assert_eq!(component_of(&s, copy), main);
    assert_eq!(s.doc().unwrap().world_bounds(copy).unwrap().x0, 200.0);
    assert_eq!(s.doc().unwrap().world_bounds(main).unwrap().x0, 0.0, "the main stays");
    healthy(&s);
}

#[test]
fn alt_dragging_a_variant_out_of_its_set_copies_an_instance() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, default, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let alt_drag = |s: &mut Session, id: NodeId, to: (f64, f64)| -> NodeId {
        ex(s, "select.set", json!({"ids": [id]}));
        let c = s.doc().unwrap().world_bounds(id).unwrap().center();
        let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
        s.pointer(&ev(PointerKind::Down, c.x, c.y)).unwrap();
        s.pointer(&ev(PointerKind::Move, (c.x + to.0) / 2.0, (c.y + to.1) / 2.0)).unwrap();
        s.pointer(&ev(PointerKind::Move, to.0, to.1)).unwrap();
        s.pointer(&ev(PointerKind::Up, to.0, to.1)).unwrap();
        let [copy] = s.selection()[..] else { panic!("one copy selected") };
        copy
    };

    // Out onto the page: extracts a linked instance of the dragged variant.
    let copy = alt_drag(&mut s, hover, (260.0, 300.0));
    assert_eq!(component_of(&s, copy), hover);
    assert_eq!(node(&s, copy).parent, Some(page));
    assert_eq!(node(&s, copy).name, node(&s, set).name);
    assert_eq!(kids(&s, set).len(), 2, "original variant stays in set");
    let hover_label = kids(&s, hover).into_iter().find(|c| node(&s, *c).name == "Label").unwrap();
    ex(&mut s, "node.set", json!({"id": hover_label, "props": {"characters": "Active"}}));
    assert_eq!(chars(&s, layer(&s, copy, "Label").unwrap()), "Active");
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(copy).is_none());
    assert_eq!(kids(&s, set).len(), 2);

    // Out into another frame: extracts a linked instance inside that frame.
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 300, "height": 200, "name": "Host"})));
    let in_frame = alt_drag(&mut s, hover, (650.0, 100.0));
    assert_eq!(component_of(&s, in_frame), hover);
    assert_eq!(node(&s, in_frame).parent, Some(frame));

    // Staying inside its own set: duplicates as a new variant inside the set.
    ex(&mut s, "node.set", json!({"id": set, "props": {"height": 200}}));
    let dc = s.doc().unwrap().world_bounds(default).unwrap().center();
    let variant_copy = alt_drag(&mut s, default, (dc.x, dc.y + 80.0));
    assert!(matches!(node(&s, variant_copy).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, variant_copy).parent, Some(set));
    assert_eq!(kids(&s, set).len(), 3);
    healthy(&s);
}

#[test]
fn alt_dragging_a_variant_over_a_sibling_or_with_space_keeps_it_a_variant() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, default, hover) = button_set(&mut s);
    let hover_kids_before = kids(&s, hover).len();

    // Over a sibling variant inside the same set: stays a variant in `set`, does not mutate sibling.
    ex(&mut s, "select.set", json!({"ids": [default]}));
    let dc = s.doc().unwrap().world_bounds(default).unwrap().center();
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, dc.x, dc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, (dc.x + hc.x) / 2.0, (dc.y + hc.y) / 2.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, hc.x, hc.y)).unwrap();
    let [sibling_drop] = s.selection()[..] else { panic!("one copy selected") };
    assert!(matches!(node(&s, sibling_drop).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, sibling_drop).parent, Some(set));
    assert_eq!(kids(&s, set).len(), 3);
    assert_eq!(kids(&s, hover).len(), hover_kids_before);

    // Alt + Space across two sets: each copy stays a variant in its own set.
    let (set2, default2, _) = button_set(&mut s);
    ex(&mut s, "node.set", json!({"id": set2, "props": {"y": 300}}));
    ex(&mut s, "select.set", json!({"ids": [hover, default2]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let space_ev = |kind, x, y| PointerEvent { alt: true, space: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&space_ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&space_ev(PointerKind::Move, hc.x, hc.y + 150.0)).unwrap();
    s.pointer(&space_ev(PointerKind::Up, hc.x, hc.y + 150.0)).unwrap();
    let copies = s.selection();
    assert_eq!(copies.len(), 2);
    assert!(matches!(node(&s, copies[0]).kind, NodeKind::Component { .. }));
    assert!(matches!(node(&s, copies[1]).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, copies[0]).parent, Some(set));
    assert_eq!(node(&s, copies[1]).parent, Some(set2));

    // Mixed selection [page_rect, variant] dragged over sibling variant: variant copy stays in `set`.
    let page_rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 600, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [page_rect, default]}));
    let dc = s.doc().unwrap().world_bounds(default).unwrap().center();
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    s.pointer(&ev(PointerKind::Down, dc.x, dc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, hc.x, hc.y)).unwrap();
    let mixed = s.selection();
    assert_eq!(mixed.len(), 2);
    assert!(matches!(node(&s, mixed[1]).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, mixed[1]).parent, Some(set));
    assert_eq!(kids(&s, hover).len(), hover_kids_before);
    healthy(&s);
}

#[test]
fn alt_dragging_mixed_selection_and_absolute_variant_onto_page_reparents_all_copies() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 200, "height": 200, "name": "Box"})));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 40, "height": 40, "parent": frame})));

    // Mixed selection [variant, rect_in_frame] dragged onto page: both copies land on page.
    ex(&mut s, "select.set", json!({"ids": [hover, rect]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, hc.x, 300.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, hc.x, 300.0)).unwrap();
    let copies = s.selection();
    assert_eq!(copies.len(), 2);
    assert_eq!(component_of(&s, copies[0]), hover);
    assert_eq!(node(&s, copies[0]).parent, Some(page));
    assert!(matches!(node(&s, copies[1]).kind, NodeKind::Rectangle));
    assert_eq!(node(&s, copies[1]).parent, Some(page));

    // Variant marked `absolute` inside a free-layout set still extracts an instance onto page.
    s.doc_mut().unwrap().get_mut(hover).unwrap().child_layout.absolute = true;
    ex(&mut s, "select.set", json!({"ids": [hover]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, hc.x, 450.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, hc.x, 450.0)).unwrap();
    let [abs_copy] = s.selection()[..] else { panic!("one copy selected") };
    assert_eq!(component_of(&s, abs_copy), hover);
    assert_eq!(node(&s, abs_copy).parent, Some(page));
    assert_eq!(kids(&s, set).len(), 2);

    // Absolute-flagged variant dropped into an auto-layout frame clears `absolute` and lands inside it.
    let al = idv(&ex(
        &mut s,
        "frame.create",
        json!({"x": 700, "y": 400, "width": 300, "height": 120, "name": "AL", "props": {"layout": "horizontal", "padding": 10}}),
    ));
    ex(&mut s, "select.set", json!({"ids": [hover]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let al_c = s.doc().unwrap().world_bounds(al).unwrap().center();
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, al_c.x, al_c.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, al_c.x, al_c.y)).unwrap();
    let [al_copy] = s.selection()[..] else { panic!("one copy selected") };
    assert_eq!(component_of(&s, al_copy), hover);
    assert_eq!(node(&s, al_copy).parent, Some(al));
    assert!(!node(&s, al_copy).child_layout.absolute);
    let cb = s.doc().unwrap().world_bounds(al_copy).unwrap();
    let ab = s.doc().unwrap().world_bounds(al).unwrap();
    assert!(ab.x0 <= cb.x0 && cb.x1 <= ab.x1 && ab.y0 <= cb.y0 && cb.y1 <= ab.y1);
    healthy(&s);
}

#[test]
fn alt_dragging_a_variant_onto_a_component_it_uses_lands_on_the_page() {
    use crate::tools::{PointerEvent, PointerKind};
    for layout in [None, Some("horizontal")] {
        let mut s = Session::new();
        let (set, _, hover) = button_set(&mut s);
        let page = s.page().unwrap();
        let mut props = json!({"name": "B"});
        if let Some(dir) = layout {
            props["layout"] = json!(dir);
        }
        let f = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 200, "height": 120, "props": props})));
        let b = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
        ex(&mut s, "instance.create", json!({"component": b, "parent": hover, "x": 4, "y": 4}));

        ex(&mut s, "select.set", json!({"ids": [hover]}));
        let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
        let bc = s.doc().unwrap().world_bounds(b).unwrap().center();
        let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
        s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
        s.pointer(&ev(PointerKind::Move, bc.x, bc.y)).unwrap();
        s.pointer(&ev(PointerKind::Up, bc.x, bc.y)).unwrap();
        let [copy] = s.selection()[..] else { panic!("one copy selected") };
        assert_eq!(component_of(&s, copy), hover);
        assert_eq!(node(&s, copy).parent, Some(page));
        assert!(!s.doc().unwrap().is_ancestor(b, copy));
        assert_eq!(kids(&s, set).len(), 2);
        assert!(crate::components::component_cycle(s.doc().unwrap()).is_none());
        healthy(&s);
    }
}

#[test]
fn alt_dragging_mixed_cycle_or_swap_onto_component_lands_on_page() {
    use crate::tools::{PointerEvent, PointerKind};
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };

    // Case 1: frame containing an instance of B alongside a variant, dropped onto B.
    let mut s = Session::new();
    let (_, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let bf = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 200, "height": 120, "props": {"name": "B"}})));
    let b = idv(&ex(&mut s, "component.create", json!({"ids": [bf]})));
    let holder = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 80, "height": 40, "props": {"name": "Holder"}})));
    ex(&mut s, "instance.create", json!({"component": b, "parent": holder, "x": 4, "y": 4}));

    ex(&mut s, "select.set", json!({"ids": [hover, holder]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let bc = s.doc().unwrap().world_bounds(b).unwrap().center();
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, bc.x, bc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, bc.x, bc.y)).unwrap();
    let copies = s.selection();
    assert_eq!(copies.len(), 2);
    for c in &copies {
        assert_eq!(node(&s, *c).parent, Some(page));
        assert!(!s.doc().unwrap().is_ancestor(b, *c));
    }
    assert_eq!(component_of(&s, copies[0]), hover);
    assert!(crate::components::component_cycle(s.doc().unwrap()).is_none());
    healthy(&s);

    // Case 2: instance with an instance-swap property pointing to B alongside a variant, dropped onto B.
    let mut s = Session::new();
    let (_, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let bf = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 200, "height": 120, "props": {"name": "B"}})));
    let b = idv(&ex(&mut s, "component.create", json!({"ids": [bf]})));
    let icon_f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 500, "width": 20, "height": 20, "props": {"name": "Icon"}})));
    let icon = idv(&ex(&mut s, "component.create", json!({"ids": [icon_f]})));
    let card_f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 80, "height": 40, "props": {"name": "Card"}})));
    let card = idv(&ex(&mut s, "component.create", json!({"ids": [card_f]})));
    let in_card = idv(&ex(&mut s, "instance.create", json!({"component": icon, "parent": card, "x": 4, "y": 4})));
    ex(&mut s, "component.addProperty", json!({"id": card, "name": "Icon", "type": "instanceSwap", "default": icon, "layer": in_card}));
    let card_inst = idv(&ex(&mut s, "instance.create", json!({"component": card, "x": 150, "y": 300})));
    ex(&mut s, "instance.setProperties", json!({"ids": [card_inst], "properties": {"Icon": b}}));

    ex(&mut s, "select.set", json!({"ids": [hover, card_inst]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let bc = s.doc().unwrap().world_bounds(b).unwrap().center();
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, bc.x, bc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, bc.x, bc.y)).unwrap();
    let copies = s.selection();
    assert_eq!(copies.len(), 2);
    for c in &copies {
        assert_eq!(node(&s, *c).parent, Some(page));
        assert!(!s.doc().unwrap().is_ancestor(b, *c));
    }
    assert_eq!(component_of(&s, copies[0]), hover);
    assert!(crate::components::component_cycle(s.doc().unwrap()).is_none());
    healthy(&s);
}

#[test]
fn alt_dragging_cycle_with_variant_over_sibling_extracts_instance_to_page() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let page = s.page().unwrap();
    let bf = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 500, "height": 400, "props": {"name": "B"}})));
    let b = idv(&ex(&mut s, "component.create", json!({"ids": [bf]})));
    let v1f =
        idv(&ex(&mut s, "frame.create", json!({"x": 20, "y": 20, "width": 100, "height": 50, "parent": b, "props": {"name": "State=Default"}})));
    let v2f = idv(&ex(&mut s, "frame.create", json!({"x": 20, "y": 100, "width": 100, "height": 50, "parent": b, "props": {"name": "State=Hover"}})));
    let set = idv(&ex(&mut s, "component.createSet", json!({"ids": [v1f, v2f]})));
    let [v1, v2] = kids(&s, set)[..] else { panic!("two variants") };
    let b_inst = idv(&ex(&mut s, "instance.create", json!({"component": b, "x": 600, "y": 0})));

    ex(&mut s, "select.set", json!({"ids": [b_inst, v1]}));
    let ic = s.doc().unwrap().world_bounds(b_inst).unwrap().center();
    let v2c = s.doc().unwrap().world_bounds(v2).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, ic.x, ic.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, v2c.x, v2c.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, v2c.x, v2c.y)).unwrap();

    let [b_copy, v1_copy] = s.selection()[..] else { panic!("two copies selected") };
    assert_eq!(node(&s, b_copy).parent, Some(page));
    assert_eq!(node(&s, v1_copy).parent, Some(page));
    assert_eq!(component_of(&s, v1_copy), v1, "extracted as a linked instance, not an independent main");
    assert_eq!(kids(&s, set).len(), 2);
    assert!(crate::components::component_cycle(s.doc().unwrap()).is_none());
    healthy(&s);
}

#[test]
fn alt_dragging_variant_with_pinned_absolute_child_extracts_instance() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let al =
        idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 200, "height": 120, "props": {"name": "AL", "layout": "horizontal"}})));
    let abs_child = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 40, "parent": al})));
    ex(&mut s, "node.set", json!({"id": abs_child, "props": {"absolute": true}}));

    ex(&mut s, "select.set", json!({"ids": [hover, abs_child]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, hc.x, hc.y + 500.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, hc.x, hc.y + 500.0)).unwrap();

    let [hover_copy, abs_copy] = s.selection()[..] else { panic!("two copies selected") };
    assert_eq!(component_of(&s, hover_copy), hover);
    assert_eq!(node(&s, hover_copy).parent, Some(page));
    assert_eq!(node(&s, abs_copy).parent, Some(al));
    assert_eq!(kids(&s, set).len(), 2);
    healthy(&s);
}

#[test]
fn alt_dragging_variant_with_unbound_swap_default_onto_target_main_lands_on_page() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let bf = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 200, "height": 120, "props": {"name": "B"}})));
    let b = idv(&ex(&mut s, "component.create", json!({"ids": [bf]})));
    ex(&mut s, "component.addProperty", json!({"id": hover, "name": "Swap", "type": "instanceSwap", "default": b}));

    ex(&mut s, "select.set", json!({"ids": [hover]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let bc = s.doc().unwrap().world_bounds(b).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, bc.x, bc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, bc.x, bc.y)).unwrap();

    let [copy] = s.selection()[..] else { panic!("one copy selected") };
    assert_eq!(component_of(&s, copy), hover);
    assert_eq!(node(&s, copy).parent, Some(page));
    assert!(!s.doc().unwrap().is_ancestor(b, copy));
    assert_eq!(kids(&s, set).len(), 2);
    assert!(crate::components::component_cycle(s.doc().unwrap()).is_none());
    healthy(&s);
}

#[test]
fn alt_dragging_variant_with_pinned_absolute_child_into_frame_places_instance_in_frame() {
    use crate::tools::{PointerEvent, PointerKind};
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let al =
        idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 200, "height": 120, "props": {"name": "AL", "layout": "horizontal"}})));
    let abs_child = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 40, "parent": al})));
    ex(&mut s, "node.set", json!({"id": abs_child, "props": {"absolute": true}}));
    let dest = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 300, "width": 300, "height": 200, "props": {"name": "Dest"}})));

    ex(&mut s, "select.set", json!({"ids": [hover, abs_child]}));
    let hc = s.doc().unwrap().world_bounds(hover).unwrap().center();
    let dc = s.doc().unwrap().world_bounds(dest).unwrap().center();
    let ev = |kind, x, y| PointerEvent { alt: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, hc.x, hc.y)).unwrap();
    s.pointer(&ev(PointerKind::Move, dc.x, dc.y)).unwrap();
    s.pointer(&ev(PointerKind::Up, dc.x, dc.y)).unwrap();

    let [hover_copy, abs_copy] = s.selection()[..] else { panic!("two copies selected") };
    assert_eq!(component_of(&s, hover_copy), hover);
    assert_eq!(node(&s, hover_copy).parent, Some(dest));
    assert_eq!(node(&s, abs_copy).parent, Some(al));
    assert!(node(&s, abs_copy).child_layout.absolute);
    assert_eq!(kids(&s, set).len(), 2);
    healthy(&s);
}

#[test]
fn pasting_a_variant_with_its_set_selected_adds_a_variant_below_the_others() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let bounds = |s: &Session, i: NodeId| s.doc().unwrap().world_bounds(i).unwrap();
    let named = |s: &Session, i: NodeId, name: &str| kids(s, i).into_iter().find(|c| node(s, *c).name == name).unwrap();
    ex(&mut s, "select.set", json!({"ids": [hover]}));
    ex(&mut s, "edit.copy", json!({}));

    // With the variant (or a layer inside it) still selected, plain paste produces an instance.
    let inst = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    assert_eq!(component_of(&s, inst), hover);
    assert_eq!(node(&s, inst).parent, Some(page));
    assert_eq!(kids(&s, set).len(), 2);
    ex(&mut s, "edit.undo", json!({}));

    let label = named(&s, hover, "Label");
    ex(&mut s, "select.set", json!({"ids": [label]}));
    let inst2 = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    assert_eq!(component_of(&s, inst2), hover);
    assert_eq!(node(&s, inst2).parent, Some(page));
    assert_eq!(kids(&s, set).len(), 2);
    ex(&mut s, "edit.undo", json!({}));

    // With the set itself selected, plain paste adds a new variant below the others.
    ex(&mut s, "select.set", json!({"ids": [set]}));
    let bottom = kids(&s, set).iter().map(|k| bounds(&s, *k).y1).fold(f64::MIN, f64::max);
    let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    assert!(matches!(node(&s, pasted).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, pasted).parent, Some(set));
    assert_eq!(kids(&s, set).len(), 3);
    assert_eq!(chars(&s, named(&s, pasted, "Label")), "Hover");
    let (b, h) = (bounds(&s, pasted), bounds(&s, hover));
    assert_eq!((b.x0, b.y0), (h.x0, bottom + 20.0));
    assert!(bounds(&s, set).y1 >= b.y1, "the set grows to hold it");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(kids(&s, set).len(), 2);
    healthy(&s);
}

#[test]
fn a_variant_pasted_into_its_set_after_the_set_moved_lands_under_the_variant() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let bounds = |s: &Session, i: NodeId| s.doc().unwrap().world_bounds(i).unwrap();
    ex(&mut s, "select.set", json!({"ids": [hover]}));
    ex(&mut s, "edit.copy", json!({}));
    let x = bounds(&s, set).x0;
    ex(&mut s, "node.set", json!({"id": set, "props": {"x": x + 1000.0}}));
    ex(&mut s, "select.set", json!({"ids": [set]}));
    let pasted = crate::params::id_of(&ex(&mut s, "edit.paste", json!({}))["ids"][0]).unwrap();
    let (b, h, sb) = (bounds(&s, pasted), bounds(&s, hover), bounds(&s, set));
    assert_eq!(b.x0, h.x0, "under the copied variant where it is now, not where it was copied");
    assert!(sb.x0 <= b.x0 && sb.x1 >= b.x1 && sb.y1 >= b.y1, "inside the set");
    healthy(&s);
}

/// Copy `main`, select `selected` and run `command` with `params`; the first pasted layer.
fn copy_then(s: &mut Session, main: NodeId, selected: &[NodeId], command: &str, params: Value) -> NodeId {
    ex(s, "select.set", json!({"ids": [main]}));
    ex(s, "edit.copy", json!({}));
    ex(s, "select.set", json!({"ids": selected}));
    crate::params::id_of(&ex(s, command, params)["ids"][0]).unwrap()
}

// Only a plain paste with the copied variants' own set, or a layer in it, selected makes new
// variants. Every other paste of a copied main into a set makes an instance of it there, as
// before: the tests below.

#[test]
fn a_variant_pasted_with_another_set_selected_is_an_instance() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let (other, ..) = button_set(&mut s);
    ex(&mut s, "node.set", json!({"id": other, "props": {"y": 300}}));
    let pasted = copy_then(&mut s, hover, &[other], "edit.paste", json!({}));
    assert_eq!(component_of(&s, pasted), hover);
    assert_eq!(node(&s, pasted).parent, Some(other));
    assert_eq!((kids(&s, set).len(), kids(&s, other).len()), (2, 3));
    healthy(&s);
}

#[test]
fn a_main_that_is_no_variant_pasted_with_a_set_selected_is_an_instance() {
    let mut s = Session::new();
    let (set, ..) = button_set(&mut s);
    let k = kit(&mut s);
    let pasted = copy_then(&mut s, k.card, &[set], "edit.paste", json!({}));
    assert_eq!(component_of(&s, pasted), k.card);
    assert_eq!(node(&s, pasted).parent, Some(set));
    healthy(&s);
}

#[test]
fn a_variant_pasted_with_its_own_set_as_an_explicit_parent_is_an_instance() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let pasted = copy_then(&mut s, hover, &[hover], "edit.paste", json!({"parent": set}));
    assert_eq!(component_of(&s, pasted), hover);
    assert_eq!(node(&s, pasted).parent, Some(set));
    healthy(&s);
}

#[test]
fn a_variant_pasted_at_a_point_with_its_set_selected_is_an_instance() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let page = s.page().unwrap();
    let pasted = copy_then(&mut s, hover, &[set], "edit.paste", json!({"x": 500, "y": 400}));
    assert_eq!(component_of(&s, pasted), hover);
    assert_eq!(node(&s, pasted).parent, Some(page));
    assert_eq!(kids(&s, set).len(), 2);
    let b = s.doc().unwrap().world_bounds(pasted).unwrap();
    assert_eq!((b.x0, b.y0), (500.0, 400.0));
    healthy(&s);
}

#[test]
fn pasting_over_or_replacing_a_variant_makes_an_instance_of_the_copied_variant() {
    for command in ["edit.pasteOver", "edit.pasteReplace"] {
        let mut s = Session::new();
        let (set, default, hover) = button_set(&mut s);
        let pasted = copy_then(&mut s, hover, &[default], command, json!({}));
        assert_eq!(component_of(&s, pasted), hover, "{command} on a variant of the copied variant's set");
        assert_eq!(node(&s, pasted).parent, Some(set), "{command}");
        healthy(&s);
    }
}

#[test]
fn duplicating_a_variant_adds_a_variant_to_its_set() {
    let mut s = Session::new();
    let (set, _, hover) = button_set(&mut s);
    let copy = crate::params::id_of(&ex(&mut s, "edit.duplicate", json!({"ids": [hover]}))["ids"][0]).unwrap();
    assert!(matches!(node(&s, copy).kind, NodeKind::Component { .. }));
    assert_eq!(node(&s, copy).parent, Some(set));
    assert_eq!(kids(&s, set).len(), 3);
    // A whole set duplicates as a new set of variants.
    let set2 = crate::params::id_of(&ex(&mut s, "edit.duplicate", json!({"ids": [set]}))["ids"][0]).unwrap();
    assert!(matches!(node(&s, set2).kind, NodeKind::ComponentSet { .. }));
    assert!(kids(&s, set2).iter().all(|v| matches!(node(&s, *v).kind, NodeKind::Component { .. })));
    healthy(&s);
}

#[test]
fn overridable_properties_stay_through_main_edits_and_reset() {
    // (what, layer, group, override on the instance, the same property edited on the main, read,
    // derivation)
    type Row = (&'static str, Layer, &'static str, Value, Option<Value>, fn(&Node) -> String, &'static str);
    let grid = serde_json::to_value(LayoutGrid::default()).unwrap();
    let export = serde_json::to_value(ExportSetting::next_after(None)).unwrap();
    let click = json!({"trigger": {"type": "onClick"}, "actions": [{"type": "back"}]});
    let rows: Vec<Row> = vec![
        (
            "fill",
            Layer::Bg,
            "fills",
            json!({"fill": "#00ff00"}),
            Some(json!({"fill": "#123456"})),
            |n| format!("{:?}", n.fills),
            "\"change the fill … of any layers\"",
        ),
        (
            "fill of the instance itself",
            Layer::Root,
            "fills",
            json!({"fill": "#abcdef"}),
            Some(json!({"fill": "#fedcba"})),
            |n| format!("{:?}", n.fills),
            "the instance is a layer too",
        ),
        (
            "stroke",
            Layer::Bg,
            "strokes",
            json!({"stroke": "#0000ff", "strokeWeight": 3}),
            Some(json!({"strokeWeight": 7})),
            |n| format!("{:?} {:?}", n.strokes, n.stroke),
            "\"change the … stroke of any layers\"",
        ),
        (
            "effects",
            Layer::Bg,
            "effects",
            json!({"effects": [{"type": "dropShadow"}]}),
            Some(json!({"effects": [{"type": "dropShadow"}, {"type": "dropShadow"}]})),
            |n| n.effects.len().to_string(),
            "\"add, edit, or remove any shadow or blur effects\"",
        ),
        ("visibility", Layer::Bg, "visible", json!({"visible": false}), None, |n| n.visible.to_string(), "hidden layers stand in for removed ones"),
        ("layer name", Layer::Bg, "name", json!({"name": "Back"}), Some(json!({"name": "Bg2"})), |n| n.name.clone(), "\"change the layer name\""),
        (
            "text content",
            Layer::Title,
            "characters",
            json!({"characters": "Override"}),
            Some(json!({"characters": "Main"})),
            |n| text(n).characters.clone(),
            "text content is overridable",
        ),
        (
            "font size",
            Layer::Title,
            "textStyle",
            json!({"fontSize": 30}),
            Some(json!({"fontSize": 18})),
            |n| text(n).style.font_size.to_string(),
            "\"change text properties, including font, weight, size …\"",
        ),
        (
            "text resizing",
            Layer::Title,
            "textStyle",
            json!({"textAutoResize": "height"}),
            Some(json!({"textAutoResize": "none"})),
            |n| format!("{:?}", text(n).auto_resize),
            "\"… letter spacing, and resizing\"",
        ),
        (
            "paragraph spacing",
            Layer::Title,
            "textStyle",
            json!({"paragraphSpacing": 8}),
            Some(json!({"paragraphSpacing": 2})),
            |n| text(n).paragraph_spacing.to_string(),
            "a text property like the others",
        ),
        (
            "wrap style",
            Layer::Title,
            "textStyle",
            json!({"wrapStyle": "balance"}),
            Some(json!({"wrapStyle": "pretty"})),
            |n| format!("{:?}", text(n).wrap_style),
            "a text property like the others (#1827)",
        ),
        (
            "padding",
            Layer::Row,
            "padding",
            json!({"padding": 9}),
            Some(json!({"padding": 1})),
            |n| format!("{:?}", n.layout.as_ref().map(|l| l.padding)),
            "\"adjust vertical and horizontal padding\" on instances",
        ),
        (
            "gap",
            Layer::Row,
            "gap",
            json!({"gap": 12}),
            Some(json!({"gap": 6})),
            |n| format!("{:?}", n.layout.as_ref().map(|l| l.gap)),
            "\"adjust gap between\" on instances",
        ),
        (
            "layout grids",
            Layer::Row,
            "grids",
            json!({"grids": [grid.clone()]}),
            Some(json!({"grids": [grid.clone(), grid.clone()]})),
            |n| n.grids.len().to_string(),
            "\"add, edit, or remove layout guides\"",
        ),
        (
            "layout grids of the instance",
            Layer::Root,
            "grids",
            json!({"grids": [grid.clone()]}),
            Some(json!({"grids": [grid.clone(), grid.clone()]})),
            |n| n.grids.len().to_string(),
            "\"add, edit, or remove layout guides\"",
        ),
        (
            "export settings",
            Layer::Bg,
            "exports",
            json!({"exports": [export.clone()]}),
            Some(json!({"exports": [export.clone(), export.clone()]})),
            |n| n.exports.len().to_string(),
            "\"add, edit, or remove export settings\"",
        ),
        (
            "prototype interactions",
            Layer::Bg,
            "interactions",
            json!({"interactions": [click.clone()]}),
            Some(json!({"interactions": [click.clone(), click.clone()]})),
            |n| n.interactions.len().to_string(),
            "interactions on an instance win over the inherited ones",
        ),
        (
            "opacity",
            Layer::Bg,
            "opacity",
            json!({"opacity": 0.5}),
            Some(json!({"opacity": 0.8})),
            |n| n.opacity.to_string(),
            "documentation silent (pinned)",
        ),
        (
            "corner radius",
            Layer::Bg,
            "corners",
            json!({"cornerRadius": 6}),
            Some(json!({"cornerRadius": 2})),
            |n| format!("{:?}", n.corners.radii),
            "documentation silent (pinned)",
        ),
    ];
    for (what, layer, group, over, main_edit, read, why) in rows {
        let mut s = Session::new();
        let k = kit(&mut s);
        let (main, copy) = (k.main(layer), k.copy(&s, layer));
        let steps = undo_len(&s);
        ex(&mut s, "node.set", json!({"id": copy, "props": over}));
        assert_eq!(undo_len(&s), steps + 1, "{what}: one undo step");
        assert!(node(&s, copy).overrides.contains(group), "{what}: a `{group}` override ({why}); has {:?}", node(&s, copy).overrides);
        let value = read(&node(&s, copy));
        assert_ne!(value, read(&node(&s, main)), "{what}: the override shows");
        if let Some(m) = main_edit {
            ex(&mut s, "node.set", json!({"id": main, "props": m}));
            assert_eq!(read(&node(&s, copy)), value, "{what}: kept when the main changes the same property ({why})");
        }
        // A structure edit of the main rebuilds every instance.
        ex(&mut s, "shape.rectangle", json!({"x": 150, "y": 60, "width": 10, "height": 10, "parent": k.card}));
        healthy(&s);
        assert_eq!(read(&node(&s, copy)), value, "{what}: kept through a rebuild");
        ex(&mut s, "component.resetOverride", json!({"id": copy, "group": group}));
        assert_eq!(read(&node(&s, copy)), read(&node(&s, main)), "{what}: reset shows the main's value");
        assert!(!node(&s, copy).overrides.contains(group), "{what}: reset clears the override");
        healthy(&s);
    }
}

#[test]
fn unrelated_main_edits_still_reach_overridden_layers() {
    // (what, layer, override, main edit of another property, read, expected, derivation)
    type Row = (&'static str, Layer, Value, Value, fn(&Node) -> String, &'static str, &'static str);
    let rows: Vec<Row> = vec![
        (
            "text content override, main font size",
            Layer::Title,
            json!({"characters": "Mine"}),
            json!({"fontSize": 24}),
            |n| format!("{} {}", text(n).characters, text(n).style.font_size),
            "Mine 24",
            "only the overridden property stays; the font follows the main",
        ),
        (
            "fill override, main corner radius",
            Layer::Bg,
            json!({"fill": "#00ff00"}),
            json!({"cornerRadius": 5}),
            |n| format!("{} {:?}", n.fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default(), n.corners.radii),
            "00FF00 [5.0, 5.0, 5.0, 5.0]",
            "changes to the main reach every property not overridden",
        ),
        (
            "padding override, main direction",
            Layer::Row,
            json!({"padding": 9}),
            json!({"layout": "vertical"}),
            |n| format!("{:?}", n.layout.as_ref().map(|l| (l.mode, l.padding))),
            "Some((Vertical, [9.0, 9.0, 9.0, 9.0]))",
            "the direction isn't an instance's to change, so it follows the main",
        ),
    ];
    for (what, layer, over, main_edit, read, expected, why) in rows {
        let mut s = Session::new();
        let k = kit(&mut s);
        let copy = k.copy(&s, layer);
        ex(&mut s, "node.set", json!({"id": copy, "props": over}));
        ex(&mut s, "node.set", json!({"id": k.main(layer), "props": main_edit}));
        healthy(&s);
        assert_eq!(read(&node(&s, copy)), expected, "{what}: {why}");
    }
}

#[test]
fn what_instances_cannot_override_is_refused() {
    // (what, command, params (`$` stands for the instance's copy of the layer), layer, derivation)
    type Row = (&'static str, &'static str, Value, Layer, &'static str);
    let rows: Vec<Row> = vec![
        ("move a layer", "node.set", json!({"id": "$", "props": {"x": 50}}), Layer::Bg, "\"position of any layers within the component\""),
        ("nudge a layer", "transform.nudge", json!({"ids": ["$"], "dx": 1, "dy": 0}), Layer::Bg, "position"),
        ("rotate a layer", "node.set", json!({"id": "$", "props": {"rotation": 15}}), Layer::Bg, "position and rotation come with the layer's place"),
        ("flip a layer", "object.flipH", json!({"ids": ["$"]}), Layer::Bg, "position"),
        (
            "change constraints",
            "node.set",
            json!({"id": "$", "props": {"constraints": {"horizontal": "right"}}}),
            Layer::Bg,
            "\"any constraints applied to the layers\"",
        ),
        (
            "take a layer out of auto layout",
            "node.set",
            json!({"id": "$", "props": {"absolute": true}}),
            Layer::Chip,
            "position, including items in an auto layout frame",
        ),
        (
            "change the auto layout direction",
            "node.set",
            json!({"id": "$", "props": {"layout": "vertical"}}),
            Layer::Row,
            "only padding and gap are adjustable on instances",
        ),
        ("remove auto layout", "layout.remove", json!({"ids": ["$"]}), Layer::Row, "structure of the instance"),
        ("reorder layers", "node.reorder", json!({"id": "$", "index": 3}), Layer::Bg, "\"the order, or z-index, of any layers within the instance\""),
        (
            "add a layer",
            "shape.rectangle",
            json!({"x": 0, "y": 0, "width": 5, "height": 5, "parent": "$"}),
            Layer::Root,
            "\"not possible to make changes to the underlying structure\"",
        ),
    ];
    for (what, cmd, params, layer, why) in rows {
        let mut s = Session::new();
        let k = kit(&mut s);
        let target = k.copy(&s, layer);
        let p: Value = serde_json::from_str(&params.to_string().replace("\"$\"", &target.0.to_string())).unwrap();
        let (before, steps) = (s.doc().unwrap().clone(), undo_len(&s));
        assert!(s.execute(cmd, &p).is_err(), "{what} is refused ({why})");
        assert_eq!(*s.doc().unwrap(), before, "{what}: nothing changed");
        assert_eq!(undo_len(&s), steps, "{what}: no undo step");
    }
    // The same edits on the main, and resizing the instance itself, are fine.
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "node.set", json!({"id": k.bg, "props": {"x": 5, "width": 150, "constraints": {"horizontal": "leftRight"}}}));
    ex(&mut s, "node.set", json!({"id": k.inst, "props": {"width": 260}}));
    let ibg = k.copy(&s, Layer::Bg);
    assert_eq!((node(&s, ibg).transform.as_coeffs()[4], node(&s, ibg).width), (5.0, 210.0), "the main's constraints apply when the instance resizes");
    assert!(node(&s, ibg).overrides.is_empty(), "layout isn't an override");
    // Placing an auto layout item is the layout's job: the x is ignored, not refused.
    let ichip = k.copy(&s, Layer::Chip);
    let x0 = node(&s, ichip).transform.as_coeffs()[4];
    ex(&mut s, "node.set", json!({"id": ichip, "props": {"x": 60}}));
    assert_eq!(node(&s, ichip).transform.as_coeffs()[4], x0, "auto layout puts the item back");
    assert!(!node(&s, ichip).overrides.contains("position"));
    // The instance's own export settings are its own like its place (documentation silent; pinned).
    let export = serde_json::to_value(ExportSetting::next_after(None)).unwrap();
    ex(&mut s, "node.set", json!({"id": k.inst, "props": {"exports": [export]}}));
    ex(&mut s, "shape.rectangle", json!({"x": 150, "y": 60, "width": 10, "height": 10, "parent": k.card}));
    assert_eq!((node(&s, k.inst).exports.len(), node(&s, k.inst).overrides.contains("exports")), (1, false));
    healthy(&s);
}

/// A "Button" set: State=Default (Bg white, Label "Default" dark, Badge, Dot) and State=Hover (Bg
/// grey, Label "Hover" blue, no Badge, the same Dot), both with a black stroke on Bg and a
/// "Show dot" boolean bound to Dot. Returns (set, default, hover).
fn button_set(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let mut variants = Vec::new();
    for (k, (state, bg, label)) in [("Default", "#ffffff", "#222222"), ("Hover", "#eeeeee", "#0000ff")].into_iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("State={state}")})));
        ex(s, "node.set", json!({"id": f, "props": {"fill": "#fafafa", "cornerRadius": 4 + 4 * k}}));
        let props = json!({"name": "Bg", "fill": bg, "stroke": "#000000", "strokeWeight": 1});
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": props}));
        ex(s, "text.create", json!({"text": state, "x": 10, "y": 10, "parent": f, "props": {"name": "Label", "fill": label}}));
        if k == 0 {
            ex(s, "shape.ellipse", json!({"x": 90, "y": 4, "width": 8, "height": 8, "parent": f, "props": {"name": "Badge", "fill": "#ff0000"}}));
        }
        ex(s, "shape.ellipse", json!({"x": 104, "y": 4, "width": 8, "height": 8, "parent": f, "props": {"name": "Dot", "fill": "#00aa00"}}));
        variants.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(s, "component.combineVariants", json!({"ids": variants.clone()})));
    ex(s, "component.addProperty", json!({"id": set, "name": "Show dot", "type": "boolean", "default": true}));
    for v in &variants {
        let dot = kids(s, *v).into_iter().find(|c| node(s, *c).name == "Dot").unwrap();
        ex(s, "component.bindProperty", json!({"layer": dot, "property": "Show dot"}));
    }
    (set, variants[0], variants[1])
}

/// The direct layer of instance `inst` mirroring a main layer named `name` (renames don't
/// matter); `None` when there is none.
fn layer(s: &Session, inst: NodeId, name: &str) -> Option<NodeId> {
    kids(s, inst).into_iter().find(|c| node(s, *c).source.is_some_and(|src| node(s, src).name == name))
}

#[test]
fn switching_variants_keeps_overrides_where_the_variants_agreed() {
    let mut s = Session::new();
    let (set, default, hover) = button_set(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    assert_eq!(component_of(&s, i), default);
    // (what, layer ("" = the instance), override, kept after the switch, derivation)
    type Row = (&'static str, &'static str, Value, bool, &'static str);
    let rows: Vec<Row> = vec![
        (
            "Bg fill (the variants differ)",
            "Bg",
            json!({"fill": "#ff00ff"}),
            false,
            "kept only if the property \"originally matched between variants\"",
        ),
        ("Bg stroke (the variants agree)", "Bg", json!({"strokeWeight": 4}), true, "names match and the stroke matched"),
        ("Label text (the variants differ)", "Label", json!({"characters": "Buy"}), true, "text layers keep their changes when their names match"),
        ("Label colour (the variants differ)", "Label", json!({"fill": "#ff8800"}), true, "\"any changes you've made to text layers\""),
        ("Dot renamed and faded (the variants agree)", "Dot", json!({"name": "My dot", "opacity": 0.5}), true, "renaming doesn't break matching"),
        ("Badge (only in Default)", "Badge", json!({"fill": "#000000"}), false, "no layer of that name in the new variant"),
        ("the instance's fill (the variants agree)", "", json!({"fill": "#123456"}), true, "names match and the fill matched"),
        ("the instance's corners (the variants differ)", "", json!({"cornerRadius": 12}), false, "the corner radius didn't match"),
    ];
    let target = |s: &Session, name: &str| if name.is_empty() { Some(i) } else { layer(s, i, name) };
    let read = |x: &Node, k: &str| match k {
        "fill" => format!("{:?}", x.fills),
        "strokeWeight" => x.stroke.weight.to_string(),
        "characters" => text(x).characters.clone(),
        "name" => x.name.clone(),
        "opacity" => x.opacity.to_string(),
        "cornerRadius" => format!("{:?}", x.corners.radii),
        other => panic!("no reader for `{other}`"),
    };
    // What each override shows before the switch.
    let mut shown: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for (what, name, over, _, _) in &rows {
        let id = target(&s, name).unwrap();
        ex(&mut s, "node.set", json!({"id": id, "props": over}));
        assert!(!node(&s, id).overrides.is_empty(), "{what}: an override");
        shown.insert(what.to_string(), over.as_object().unwrap().keys().map(|k| read(&node(&s, id), k)).collect());
    }
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Show dot": false}}));
    let steps = undo_len(&s);
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Hover"}}));
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    healthy(&s);
    assert_eq!(component_of(&s, i), hover);
    for (what, name, over, kept, why) in &rows {
        let Some(id) = target(&s, name) else {
            assert!(!kept, "{what}: gone ({why})");
            continue;
        };
        let (n, main) = (node(&s, id), node(&s, if id == i { hover } else { node(&s, id).source.unwrap() }));
        for (k, overridden) in over.as_object().unwrap().keys().zip(&shown[&what.to_string()]) {
            let expected = if *kept { overridden.clone() } else { read(&main, k) };
            assert_eq!(read(&n, k), expected, "{what}: {} ({why})", if *kept { "kept" } else { "shows the new variant" });
        }
    }
    let dot = layer(&s, i, "Dot").unwrap();
    assert!(!node(&s, dot).visible, "property values stay across variants (documentation silent; pinned)");
    // Switching back doesn't bring dropped overrides back.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"State": "Default"}}));
    assert_eq!(fill(&s, layer(&s, i, "Bg").unwrap()), "FFFFFF");
    assert_eq!(chars(&s, layer(&s, i, "Label").unwrap()), "Buy");
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!(component_of(&s, i), default, "undo restores the variant ...");
    assert_eq!(fill(&s, layer(&s, i, "Bg").unwrap()), "FF00FF", "... and its overrides");
    healthy(&s);
}

/// A "Layout" set: Row (horizontal, hugging, a 40 wide "A") and Stacked (vertical, fixed 300 wide,
/// "A" filling it). Returns (set, row, stacked).
fn layout_set(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let mut variants = Vec::new();
    for (k, (name, props, child)) in [
        ("Layout=Row", json!({"layout": "horizontal", "gap": 8, "sizingH": "hug", "sizingV": "hug", "fills": []}), json!({})),
        (
            "Layout=Stacked",
            json!({"layout": "vertical", "gap": 8, "sizingH": "fixed", "width": 300, "sizingV": "hug", "fills": []}),
            json!({"sizingH": "fill"}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let c = idv(&ex(s, "node.create", json!({"type": "component", "name": name, "x": k as f64 * 400.0, "props": props})));
        ex(s, "node.create", json!({"type": "rectangle", "parent": c, "name": "A", "width": 40, "height": 20, "props": child}));
        variants.push(c);
    }
    let set = idv(&ex(s, "component.combineVariants", json!({"ids": variants.clone()})));
    (set, variants[0], variants[1])
}

#[test]
fn switching_variants_takes_the_new_variants_resizing_unless_the_instance_set_its_own() {
    let mut s = Session::new();
    let (set, row, stacked) = layout_set(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    assert_eq!(component_of(&s, i), row);
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Layout": "Stacked"}}));
    assert_eq!(component_of(&s, i), stacked);
    let direct = idv(&ex(&mut s, "instance.create", json!({"component": stacked, "x": 0, "y": 400})));
    let (n, d) = (node(&s, i), node(&s, direct));
    assert_eq!(n.child_layout.sizing_h, Sizing::Fixed, "Row's Hug was never the instance's own: it takes Stacked's Fixed");
    assert_eq!((n.width, n.child_layout.sizing_h), (d.width, d.child_layout.sizing_h), "the same as an instance made from Stacked");
    let a = layer(&s, i, "A").unwrap();
    assert_eq!((node(&s, a).child_layout.sizing_h, node(&s, a).width), (Sizing::Fill, 300.0), "A fills the 300 wide instance");
    // Filling an auto layout parent afterwards leaves A filling, with nothing turned into an override.
    let col = idv(&ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "name": "Column", "x": 600, "y": 0, "width": 500, "props": {"layout": "vertical", "sizingH": "fixed", "sizingV": "hug", "fills": []}}),
    ));
    ex(&mut s, "node.reparent", json!({"ids": [i], "parent": col}));
    ex(&mut s, "node.set", json!({"ids": [i], "props": {"sizingH": "fill"}}));
    let a = layer(&s, i, "A").unwrap();
    assert_eq!(node(&s, a).child_layout.sizing_h, Sizing::Fill, "A still fills");
    assert!(!node(&s, a).overrides.contains("resizing"), "A's resizing is still the main's");
    assert_eq!(node(&s, a).width, node(&s, i).width);
    // Resizing the instance set itself stays across a switch.
    let own = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 600})));
    ex(&mut s, "node.set", json!({"ids": [own], "props": {"minWidth": 120}}));
    ex(&mut s, "instance.setProperties", json!({"ids": [own], "properties": {"Layout": "Stacked"}}));
    assert_eq!(node(&s, own).child_layout.min_w, Some(120.0), "its own min width stays");
    assert_eq!(node(&s, own).child_layout.sizing_h, Sizing::Fixed, "its sizing, still Row's, follows Stacked");
    healthy(&s);
}

#[test]
fn variant_combinations_order_default_and_conflicts() {
    let mut s = Session::new();
    // Two variants created right to left: the layer order and the top-left corner disagree.
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 80, "height": 40, "name": "Size=Large, State=Default"})));
    let b = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Size=Small, State=Default"})));
    let c = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 80, "width": 80, "height": 40, "name": "Size=Small, State=Hover"})));
    let mut v = Vec::new();
    for f in [a, b, c] {
        v.push(idv(&ex(&mut s, "component.create", json!({"ids": [f]}))));
    }
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": v.clone()})));
    // Default: "the variant in the top-left corner".
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 300})));
    assert_eq!(component_of(&s, i), v[1], "the top-left variant is the default");
    let props = ex(&mut s, "component.properties", json!({"id": set}));
    assert_eq!(props["properties"][0]["default"], json!("Small"), "the default value is the top-left variant's");
    // Making Large the default moves its variant to the top-left corner (one undo step).
    let steps = undo_len(&s);
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "Size", "default": "Large"}));
    assert_eq!(undo_len(&s), steps + 1);
    let j = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 400})));
    assert_eq!(component_of(&s, j), v[0], "the new default is the top-left variant");
    // Reordering properties rewrites every variant's name to the new order.
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "State", "index": 0}));
    assert_eq!(node(&s, v[2]).name, "State=Hover, Size=Small");
    let props = ex(&mut s, "component.properties", json!({"id": i}));
    assert_eq!(props["properties"][0]["name"], json!("State"), "the order shows in the properties");
    // A missing combination picks the variant matching the most values (documentation silent; pinned).
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Size": "Large", "State": "Hover"}}));
    assert!(v.contains(&component_of(&s, i)));
    // Two variants with the same values are a conflict, reported until resolved.
    assert_eq!(ex(&mut s, "component.properties", json!({"id": set}))["conflicts"], json!([]));
    ex(&mut s, "component.editProperty", json!({"id": set, "name": "State", "value": "Hover", "newValue": "Default"}));
    let conflicts = ex(&mut s, "component.properties", json!({"id": set}))["conflicts"].clone();
    assert_eq!(conflicts, json!([[v[1].0, v[2].0]]), "duplicate variant combinations are reported as a conflict");
    healthy(&s);
}

/// Components "From" and "To" with layers named alike ("Bg" rectangle, "Title" text) and one only
/// "From" has ("Mark"); an instance of From with overrides on all three. Returns (from, to, inst).
fn swap_kit(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let mut comps = Vec::new();
    for (k, name) in ["From", "To"].iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 100, "height": 40, "name": name})));
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 40, "parent": f, "props": {"name": "Bg", "fill": "#eeeeee"}}));
        ex(s, "text.create", json!({"text": name, "x": 4, "y": 4, "parent": f, "props": {"name": "Title"}}));
        if k == 0 {
            ex(s, "shape.ellipse", json!({"x": 80, "y": 4, "width": 8, "height": 8, "parent": f, "props": {"name": "Mark"}}));
        }
        comps.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    let i = idv(&ex(s, "instance.create", json!({"component": comps[0], "x": 0, "y": 200})));
    let ks = kids(s, i);
    ex(s, "node.set", json!({"id": ks[0], "props": {"fill": "#ff00ff"}}));
    ex(s, "node.set", json!({"id": ks[1], "props": {"characters": "Mine", "fill": "#00ff00"}}));
    ex(s, "node.set", json!({"id": ks[2], "props": {"opacity": 0.3}}));
    (comps[0], comps[1], i)
}

#[test]
fn swaps_keep_overrides_by_layer_name() {
    // (how, command, kept on Bg, derivation)
    let rows: [(&str, &str, bool, &str); 2] = [
        ("the instance menu", "instance.swap", true, "the layer names of the current instance and the instance you're selecting must match"),
        ("the Assets panel", "instance.swapAt", false, "an Assets-panel swap keeps only text overrides"),
    ];
    for (how, cmd, bg_kept, why) in rows {
        let mut s = Session::new();
        let (_from, to, i) = swap_kit(&mut s);
        let steps = undo_len(&s);
        let p = if cmd == "instance.swap" { json!({"ids": [i], "component": to}) } else { json!({"component": to, "x": 50, "y": 220}) };
        ex(&mut s, cmd, p);
        assert_eq!(undo_len(&s), steps + 1, "{how}: one undo step");
        healthy(&s);
        assert_eq!(component_of(&s, i), to, "{how}: swapped");
        let (bg, title) = (layer(&s, i, "Bg").unwrap(), layer(&s, i, "Title").unwrap());
        assert_eq!(fill(&s, bg) == "FF00FF", bg_kept, "{how}: Bg fill ({why})");
        assert_eq!((chars(&s, title), fill(&s, title)), ("Mine".to_string(), "00FF00".to_string()), "{how}: text layers keep their changes");
        assert!(layer(&s, i, "Mark").is_none(), "{how}: a layer the new main lacks goes with its overrides");
    }
    // Instance swap properties: preferred values are offered first, any component is allowed.
    let mut s = Session::new();
    let (from, to, _) = swap_kit(&mut s);
    let (icon, shape, button, nested) = crate::components::tests::button(&mut s);
    let _ = (shape, from);
    ex(&mut s, "component.addProperty", json!({"id": button, "name": "Icon", "type": "instanceSwap", "layer": nested, "preferred": [icon]}));
    let props = ex(&mut s, "component.properties", json!({"id": button}));
    assert_eq!(props["properties"][0]["preferred"], json!([icon.0]));
    let b = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 600, "y": 600})));
    ex(&mut s, "instance.setProperties", json!({"ids": [b], "properties": {"Icon": to}}));
    assert_eq!(component_of(&s, copy_of(&s, b, nested)), to, "a component outside the preferred values can still be picked");
    healthy(&s);
}

#[test]
fn swapping_to_a_component_of_another_set_takes_its_properties() {
    // Documentation silent beyond name matching (pinned): the instance shows the other set's
    // default variant's layers and offers that set's properties.
    let mut s = Session::new();
    let (set, _default, _hover) = button_set(&mut s);
    let a = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 500, "width": 60, "height": 20, "name": "Kind=Solid"})));
    ex(&mut s, "text.create", json!({"text": "Tag", "x": 2, "y": 2, "parent": a, "props": {"name": "Label"}}));
    let tag = idv(&ex(&mut s, "component.create", json!({"ids": [a]})));
    let tags = idv(&ex(&mut s, "component.combineVariants", json!({"ids": [tag]})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 200})));
    let t = layer(&s, i, "Label").unwrap();
    ex(&mut s, "node.set", json!({"id": t, "props": {"characters": "Kept"}}));
    ex(&mut s, "instance.swap", json!({"ids": [i], "component": tags}));
    healthy(&s);
    assert_eq!(component_of(&s, i), tag);
    assert_eq!(chars(&s, layer(&s, i, "Label").unwrap()), "Kept");
    let props = ex(&mut s, "component.properties", json!({"id": i}));
    assert_eq!(props["set"], json!(tags.0));
    assert_eq!(props["properties"][0]["name"], json!("Kind"));
}

#[test]
fn hidden_exposed_instances_hide_their_properties() {
    let mut s = Session::new();
    let (_icon, _shape, button, nested) = crate::components::tests::button(&mut s);
    ex(&mut s, "component.exposeInstance", json!({"id": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    assert_eq!(ex(&mut s, "instance.exposed", json!({"id": i}))["instances"].as_array().unwrap().len(), 1);
    // "Hidden nested instances hide their attached properties."
    let t = copy_of(&s, i, nested);
    ex(&mut s, "node.set", json!({"id": t, "props": {"visible": false}}));
    assert_eq!(ex(&mut s, "instance.exposed", json!({"id": i}))["instances"], json!([]));
}

#[test]
fn detach_reset_push_and_restore() {
    // Detach: "a regular frame, while keeping the current layers and properties".
    let mut s = Session::new();
    let k = kit(&mut s);
    let row = k.copy(&s, Layer::Row);
    ex(&mut s, "node.set", json!({"id": row, "props": {"padding": 9}}));
    let t = k.copy(&s, Layer::Bg);
    ex(&mut s, "node.set", json!({"id": t, "props": {"fill": "#00ff00"}}));
    let look = figcraft_render::render_node(s.doc().unwrap(), k.inst, 1.0).unwrap();
    let steps = undo_len(&s);
    ex(&mut s, "component.detach", json!({"ids": [k.inst]}));
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(node(&s, k.inst).kind.type_name(), "FRAME");
    assert_eq!(figcraft_render::render_node(s.doc().unwrap(), k.inst, 1.0).unwrap().data(), look.data(), "the look is kept");
    assert_eq!(node(&s, row).layout.as_ref().map(|l| l.padding), Some([9.0; 4]));
    healthy(&s);

    // Reset all: every layer shows its main again, property values go back to their defaults;
    // the instance keeps its size (documentation silent; pinned).
    let mut s = Session::new();
    let k = kit(&mut s);
    let grid = serde_json::to_value(LayoutGrid::default()).unwrap();
    let t = k.copy(&s, Layer::Row);
    ex(&mut s, "node.set", json!({"id": t, "props": {"padding": 9, "grids": [grid]}}));
    let t = k.copy(&s, Layer::Title);
    ex(&mut s, "node.set", json!({"id": t, "props": {"characters": "Mine", "paragraphSpacing": 6}}));
    ex(&mut s, "node.set", json!({"id": k.inst, "props": {"width": 240}}));
    ex(&mut s, "component.resetInstance", json!({"ids": [k.inst]}));
    healthy(&s);
    let (row, title) = (node(&s, k.copy(&s, Layer::Row)), node(&s, k.copy(&s, Layer::Title)));
    assert_eq!((row.layout.as_ref().map(|l| l.padding), row.grids.len()), (Some([4.0; 4]), 0));
    assert_eq!((text(&title).characters.as_str(), text(&title).paragraph_spacing), ("Hello", 0.0));
    assert_eq!(node(&s, k.inst).width, 240.0);

    // Push changes: the instance's overrides become the main's ("cannot push changes to nested
    // components": from a nested layer they still go to the outer main).
    let mut s = Session::new();
    let (icon, shape, button, nested) = crate::components::tests::button(&mut s);
    let a = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 300, "y": 400})));
    let b = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 600, "y": 400})));
    let ishape = copy_of(&s, a, copy_of(&s, nested, shape));
    ex(&mut s, "node.set", json!({"id": ishape, "props": {"fill": "#ff00ff"}}));
    let label = kids(&s, a)[1];
    ex(&mut s, "node.set", json!({"id": label, "props": {"paragraphSpacing": 5}}));
    ex(&mut s, "component.pushChanges", json!({"id": ishape}));
    healthy(&s);
    assert_eq!(fill(&s, copy_of(&s, nested, shape)), "FF00FF", "the outer main's nested instance takes it");
    assert_eq!(fill(&s, shape), "111111", "the nested instance's own main doesn't");
    assert_eq!(fill(&s, copy_of(&s, b, copy_of(&s, nested, shape))), "FF00FF", "other instances follow");
    assert_eq!(text(&node(&s, kids(&s, button)[1])).paragraph_spacing, 5.0, "text properties are pushed");
    assert!(node(&s, ishape).overrides.is_empty() && node(&s, label).overrides.is_empty());
    let _ = icon;

    // Go to main selects it; restore main brings a deleted main back from an instance
    // (`components_tests::deleted_main_keeps_instances_and_restores`).
    let mut s = Session::new();
    let k = kit(&mut s);
    let t = k.copy(&s, Layer::Title);
    ex(&mut s, "component.goToMain", json!({"id": t}));
    assert_eq!(s.selection(), vec![k.card]);
}

#[test]
fn auto_layout_instances_follow_their_main() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Chip"})));
    for _ in 0..2 {
        ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": f}));
    }
    ex(&mut s, "node.set", json!({"id": f, "props": {"layout": "horizontal", "padding": 8, "gap": 4, "sizingH": "hug", "sizingV": "hug"}}));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": chip, "x": 0, "y": 100})));
    assert_eq!((node(&s, i).width, node(&s, i).height), (60.0, 36.0), "8 + 20 + 4 + 20 + 8 by 8 + 20 + 8");
    // Padding on the instance is an override; the main's gap and direction still reach it.
    ex(&mut s, "node.set", json!({"id": i, "props": {"padding": 2}}));
    ex(&mut s, "node.set", json!({"id": chip, "props": {"gap": 10}}));
    assert_eq!(node(&s, i).width, 2.0 + 20.0 + 10.0 + 20.0 + 2.0, "the hug follows the main's gap and the instance's padding");
    ex(&mut s, "node.set", json!({"id": chip, "props": {"layout": "vertical"}}));
    let l = node(&s, i).layout.unwrap();
    assert_eq!((l.mode, l.padding, l.gap), (LayoutMode::Vertical, [2.0; 4], 10.0));
    assert_eq!((node(&s, i).width, node(&s, i).height), (24.0, 2.0 + 20.0 + 10.0 + 20.0 + 2.0));
    // The direction is the main's: refused on the instance.
    assert!(s.execute("node.set", &json!({"id": i, "props": {"layout": "horizontal"}})).is_err());
    assert!(s.execute("layout.remove", &json!({"ids": [i]})).is_err());
    // Min / max width on the instance is its own (documentation silent; pinned).
    ex(&mut s, "node.set", json!({"id": i, "props": {"minWidth": 80}}));
    assert_eq!(node(&s, i).width, 80.0);
    ex(&mut s, "node.set", json!({"id": chip, "props": {"gap": 12}}));
    assert_eq!(node(&s, i).child_layout.min_w, Some(80.0));
    healthy(&s);
}

#[test]
fn a_new_component_set_is_named_after_its_first_variant() {
    // "Button/State=Hover" groups under "Button": the set takes the path before the last '/'.
    // A bare property name ("State=Default, Size=Small") names no set, and neither does an empty
    // name: the set gets the next numbered default, like a new component. A plain name is kept.
    let rows = [
        ("Button/State=Hover", "Button", "slash-prefixed: the path before the last '/'"),
        ("Icons/Arrow/Dir=Up", "Icons/Arrow", "nested path: everything before the last '/'"),
        ("State=Default, Size=Small", "Component 1", "bare prop=value: not \"State\""),
        ("", "Component 1", "empty name: the numbered default"),
    ];
    for (name, expected, why) in rows {
        let mut s = Session::new();
        let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20})));
        ex(&mut s, "node.set", json!({"id": f, "props": {"name": name}}));
        let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
        assert_eq!(node(&s, c).name, name, "{why}: the variant keeps its name");
        let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": [c]})));
        assert_eq!(node(&s, set).name, expected, "{why}");
        healthy(&s);
    }

    // Add variant on a lone component (a variant property on it) wraps it in a set named after it.
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let set = idv(&ex(&mut s, "component.addProperty", json!({"id": c, "name": "State", "type": "variant"})));
    assert_eq!(node(&s, set).name, "Button");
    assert_eq!(node(&s, c).name, "State=Default");
    healthy(&s);
}

/// "You can't delete a layer or object from an instance. If you try, Figma will only toggle the
/// layer's visibility instead of removing it." (Guide to auto layout; the flows article says the
/// same). Delete hides the layer, an override; the main component is untouched.
#[test]
fn deleting_a_layer_inside_an_instance_hides_it_instead() {
    let mut s = Session::new();
    let k = kit(&mut s);
    let target = k.copy(&s, Layer::Bg);
    let steps = undo_len(&s);
    let r = s.execute("edit.delete", &json!({"ids": [target]})).unwrap();
    assert_eq!((r["hidden"].clone(), r["deleted"].clone()), (json!([target]), json!([])));
    let doc = s.doc().unwrap();
    assert!(doc.node(target).is_some_and(|n| !n.visible), "hidden, not removed");
    assert!(doc.node(k.bg).is_some_and(|n| n.visible), "the main is untouched");
    assert_eq!(doc.node(k.inst).unwrap().children.len(), doc.node(k.card).unwrap().children.len(), "the structure is intact");
    assert_eq!(undo_len(&s), steps + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(target).is_some_and(|n| n.visible));
    // The instance itself still goes away.
    s.execute("edit.delete", &json!({"ids": [k.inst]})).unwrap();
    assert!(s.doc().unwrap().node(k.inst).is_none());
}

/// Issue 2090 item 2: after a main's child is set to fill, the instance's copy must match the main's
/// child (sizing, size) and the copy's parent must match the main's parent sizing. Relative, not
/// absolute, so it holds whatever the cross-axis rule is.
fn fill_matches_main(horizontal: bool, axis: &str) {
    let hug_axis = if horizontal { "sizingV" } else { "sizingH" };
    fill_matches_main_hugging(horizontal, axis, hug_axis);
}

/// As `fill_matches_main`, with the axis the main root hugs given explicitly.
fn fill_matches_main_hugging(horizontal: bool, axis: &str, hug_axis: &str) {
    let mut s = Session::new();
    let mode = if horizontal { "horizontal" } else { "vertical" };
    let comp = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 60, "name": "Note"})));
    let bar = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 3, "height": 20, "parent": comp, "props": {"name": "Bar"}})));
    ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 40, "parent": comp, "props": {"name": "Body"}}));
    ex(&mut s, "node.set", json!({"id": comp, "props": {"layout": mode, "gap": 12, "padding": 10, hug_axis: "hug"}}));
    let comp = idv(&ex(&mut s, "component.create", json!({"ids": [comp]})));
    let inst = idv(&ex(&mut s, "instance.create", json!({"component": comp, "x": 400, "y": 0})));
    let bar = if node(&s, bar).parent.is_some() { bar } else { kids(&s, comp)[0] };
    ex(&mut s, "node.set", json!({"id": bar, "props": {axis: "fill"}}));
    let ibar = copy_of(&s, inst, bar);
    let (m, c) = (node(&s, bar), node(&s, ibar));
    let (mp, cp) = (node(&s, comp), node(&s, inst));
    eprintln!(
        "{axis}: main bar {}x{} sizing {:?}/{:?}; copy {}x{} sizing {:?}/{:?}; main parent {}x{} {:?}/{:?}; inst {}x{} {:?}/{:?}",
        m.width,
        m.height,
        m.child_layout.sizing_h,
        m.child_layout.sizing_v,
        c.width,
        c.height,
        c.child_layout.sizing_h,
        c.child_layout.sizing_v,
        mp.width,
        mp.height,
        mp.child_layout.sizing_h,
        mp.child_layout.sizing_v,
        cp.width,
        cp.height,
        cp.child_layout.sizing_h,
        cp.child_layout.sizing_v
    );
    assert_eq!((c.child_layout.sizing_h, c.child_layout.sizing_v), (m.child_layout.sizing_h, m.child_layout.sizing_v), "copy sizing");
    assert_eq!((c.width, c.height), (m.width, m.height), "copy size matches main child");
    assert_eq!(
        (cp.child_layout.sizing_h, cp.child_layout.sizing_v),
        (mp.child_layout.sizing_h, mp.child_layout.sizing_v),
        "parent sizing matches main parent"
    );
}

#[test]
fn instance_follows_main_child_fill_on_the_cross_axis() {
    fill_matches_main(true, "sizingV");
}

#[test]
fn instance_follows_main_child_fill_on_the_main_axis() {
    fill_matches_main(true, "sizingH");
}

#[test]
fn instance_follows_main_child_fill_along_a_hugging_main_axis() {
    fill_matches_main_hugging(true, "sizingH", "sizingH");
}

/// A horizontal auto layout main hugging its width, with a "Bar" and a "Body" child, and an instance.
fn hugging_note(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let comp = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 60, "name": "Note"})));
    let bar = idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 3, "height": 20, "parent": comp, "props": {"name": "Bar"}})));
    ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 40, "parent": comp, "props": {"name": "Body"}}));
    ex(s, "node.set", json!({"id": comp, "props": {"layout": "horizontal", "gap": 12, "padding": 10, "sizingH": "hug"}}));
    let comp = idv(&ex(s, "component.create", json!({"ids": [comp]})));
    let inst = idv(&ex(s, "instance.create", json!({"component": comp, "x": 400, "y": 0})));
    let bar = if node(s, bar).parent.is_some() { bar } else { kids(s, comp)[0] };
    (comp, inst, bar)
}

fn sizing_h(s: &Session, id: NodeId) -> Sizing {
    node(s, id).child_layout.sizing_h
}

/// Measured in Figma: the main's root turning Fixed (set directly) reaches a plain instance, and
/// the main going back to Hug brings it back.
#[test]
fn a_plain_instances_resizing_follows_the_mains_root_both_ways() {
    let mut s = Session::new();
    let (comp, inst, _) = hugging_note(&mut s);
    assert_eq!(sizing_h(&s, inst), Sizing::Hug);
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "fixed"}}));
    assert_eq!(sizing_h(&s, comp), Sizing::Fixed);
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed, "the instance turns Fixed with its main");
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "hug"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Hug, "and back to Hug with it");
}

/// Measured in Figma: a child set to Fill along the hugging axis turns the main Fixed; the plain
/// instance follows it, and follows it back to Hug.
#[test]
fn a_plain_instance_goes_fixed_and_back_to_hug_with_its_main() {
    let mut s = Session::new();
    let (comp, inst, bar) = hugging_note(&mut s);
    ex(&mut s, "node.set", json!({"id": bar, "props": {"sizingH": "fill"}}));
    assert_eq!(sizing_h(&s, comp), Sizing::Fixed);
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "hug"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Hug);
}

/// Measured in Figma: an instance whose width was typed keeps that Fixed width through both
/// changes, while its height kept hugging its content. Figma keeps one size override for both
/// axes, as FigCraft does: with the width typed, a change to a fixed main's height does not reach
/// the instance, and the only size reset is "Reset size" (measured 2026-11-09).
#[test]
fn an_instance_with_a_typed_width_keeps_it_when_the_main_turns_fixed_and_back() {
    let mut s = Session::new();
    let (comp, inst, bar) = hugging_note(&mut s);
    ex(&mut s, "node.set", json!({"id": inst, "props": {"width": 200}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    assert_eq!(node(&s, inst).width, 200.0);
    ex(&mut s, "node.set", json!({"id": bar, "props": {"sizingH": "fill"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    assert_eq!(node(&s, inst).width, 200.0, "the typed width stays");
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "hug"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed, "still Fixed after the main hugs again");
    assert_eq!(node(&s, inst).width, 200.0);
}

/// An instance placed in an auto layout frame and set to Fill there keeps Fill when its main changes.
#[test]
fn an_instance_filling_its_auto_layout_parent_keeps_fill_when_the_main_changes() {
    let mut s = Session::new();
    let (comp, inst, bar) = hugging_note(&mut s);
    let row = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 500, "height": 100, "name": "Row"})));
    ex(&mut s, "node.set", json!({"id": row, "props": {"layout": "horizontal"}}));
    ex(&mut s, "node.reparent", json!({"ids": [inst], "parent": row}));
    ex(&mut s, "node.set", json!({"id": inst, "props": {"sizingH": "fill"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fill);
    ex(&mut s, "node.set", json!({"id": bar, "props": {"sizingH": "fill"}}));
    assert_eq!(sizing_h(&s, comp), Sizing::Fixed);
    assert_eq!(sizing_h(&s, inst), Sizing::Fill, "its own Fill in the row is kept");
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "hug"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fill);
}

/// Inferred (Figma was measured only with a typed width): a Fixed set directly on an instance's
/// root, with no width typed, is an override the sync keeps when the main's root turns Hug, Fixed
/// and Hug again.
#[test]
fn an_instance_root_set_to_fixed_keeps_it_through_the_mains_resizing_changes() {
    let mut s = Session::new();
    let (comp, inst, _) = hugging_note(&mut s);
    ex(&mut s, "node.set", json!({"id": inst, "props": {"sizingH": "fixed"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    assert!(node(&s, inst).overrides.contains("resizing"), "{:?}", node(&s, inst).overrides);
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "fixed"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    ex(&mut s, "node.set", json!({"id": comp, "props": {"sizingH": "hug"}}));
    assert_eq!(sizing_h(&s, comp), Sizing::Hug);
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed, "its own Fixed stays after the main hugs again");
}

/// Resetting that instance brings its resizing back to the main's.
#[test]
fn resetting_an_instance_brings_its_own_resizing_back_to_the_mains() {
    let mut s = Session::new();
    let (_, inst, _) = hugging_note(&mut s);
    ex(&mut s, "node.set", json!({"id": inst, "props": {"sizingH": "fixed"}}));
    assert_eq!(sizing_h(&s, inst), Sizing::Fixed);
    ex(&mut s, "component.resetInstance", json!({"ids": [inst]}));
    assert!(!node(&s, inst).overrides.contains("resizing"));
    assert_eq!(sizing_h(&s, inst), Sizing::Hug, "the main hugs");
}

/// Create multiple components (#2088): each selected layer becomes its own component in place,
/// keeping its name and position; all stay selected and one undo reverts them all.
#[test]
fn create_multiple_components_keeps_names_and_places_and_is_one_undo_step() {
    let mut s = Session::new();
    let mut frames = Vec::new();
    for (i, name) in ["Card", "Badge", "Tile"].into_iter().enumerate() {
        let x = 150.0 * i as f64;
        let v = s.execute("frame.create", &json!({"x": x, "y": 20, "width": 100, "height": 60})).unwrap();
        let f = id_of(&v["id"]).unwrap();
        s.execute("object.rename", &json!({"ids": [f], "name": name})).unwrap();
        frames.push(f);
    }
    let before = undo_len(&s);
    let out = s.execute("component.createMultiple", &json!({"ids": frames})).unwrap();
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let made: Vec<NodeId> = out["ids"].as_array().unwrap().iter().filter_map(id_of).collect();
    assert_eq!(made.len(), 3);
    assert_eq!(s.selection(), made, "all of them stay selected");
    let doc = s.doc().unwrap();
    for (i, (c, name)) in made.iter().zip(["Card", "Badge", "Tile"]).enumerate() {
        let n = doc.node(*c).unwrap();
        assert!(matches!(n.kind, NodeKind::Component { .. }), "{name} is a component");
        assert_eq!(n.name, name);
        let b = doc.world_bounds(*c).unwrap();
        assert_eq!((b.x0, b.y0), (150.0 * i as f64, 20.0), "{name} stays in place");
    }
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(frames.iter().all(|f| matches!(doc.node(*f).map(|n| &n.kind), Some(NodeKind::Frame))), "one undo restores the frames");
}

/// Frames named `names` at x = 150 * i (mirrored when `reverse`), y 20, 100 x 60.
fn named_frames(s: &mut Session, names: &[&str], reverse: bool) -> Vec<NodeId> {
    let n = names.len();
    names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let x = 150.0 * if reverse { n - 1 - i } else { i } as f64;
            let v = s.execute("frame.create", &json!({"x": x, "y": 20, "width": 100, "height": 60})).unwrap();
            let f = id_of(&v["id"]).unwrap();
            s.execute("object.rename", &json!({"ids": [f], "name": name})).unwrap();
            f
        })
        .collect()
}

/// The set's name and its children's names in layer order.
fn set_names(s: &Session, set: NodeId) -> (String, Vec<String>) {
    let doc = s.doc().unwrap();
    let n = doc.node(set).unwrap();
    (n.name.clone(), n.children.iter().map(|c| doc.node(*c).unwrap().name.clone()).collect())
}

/// The set's variant names ordered by world x.
fn names_by_x(s: &Session, set: NodeId) -> Vec<String> {
    let doc = s.doc().unwrap();
    let mut v: Vec<(f64, String)> =
        doc.node(set).unwrap().children.iter().map(|c| (doc.world_bounds(*c).unwrap().x0, doc.node(*c).unwrap().name.clone())).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v.into_iter().map(|(_, n)| n).collect()
}

/// Create component set (#2088, measured in Figma): variants "Property 1=<name>" in left-to-right
/// order, the set "Component 1", wrapped in place 20 px around, selected, one undo step.
#[test]
fn create_set_names_variants_by_layer_name_and_wraps_in_place() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["Primary", "Secondary", "Ghost"], false);
    let before = undo_len(&s);
    let out = s.execute("component.createSet", &json!({"ids": frames})).unwrap();
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let set = id_of(&out["id"]).unwrap();
    assert_eq!(s.selection(), vec![set], "the set is selected");
    assert_eq!(set_names(&s, set).0, "Component 1");
    assert_eq!(names_by_x(&s, set), ["Property 1=Primary", "Property 1=Secondary", "Property 1=Ghost"]);
    let doc = s.doc().unwrap();
    for (i, c) in doc.node(set).unwrap().children.iter().enumerate() {
        assert!(matches!(doc.node(*c).unwrap().kind, NodeKind::Component { .. }));
        let b = doc.world_bounds(*c).unwrap();
        assert_eq!((b.x0, b.y0), (150.0 * i as f64, 20.0), "frames stay put");
    }
    let sb = doc.world_bounds(set).unwrap();
    assert_eq!((sb.x0, sb.y0, sb.x1, sb.y1), (-20.0, 0.0, 420.0, 100.0), "20 px on every side");
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(set).is_none());
    assert!(frames.iter().all(|f| matches!(doc.node(*f).map(|n| &n.kind), Some(NodeKind::Frame))), "one undo restores the frames");
}

#[test]
fn create_set_orders_left_to_right_whatever_the_selection_order() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["A", "B", "C"], true);
    let out = s.execute("component.createSet", &json!({"ids": frames})).unwrap();
    let set = id_of(&out["id"]).unwrap();
    assert_eq!(names_by_x(&s, set), ["Property 1=C", "Property 1=B", "Property 1=A"]);
    let (_, kids) = set_names(&s, set);
    assert_eq!(kids.len(), 3);
}

#[test]
fn create_set_keeps_names_already_in_prop_value_form() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["Size=Small", "Size=Large", "Size=Medium"], false);
    let out = s.execute("component.createSet", &json!({"ids": frames})).unwrap();
    let set = id_of(&out["id"]).unwrap();
    assert_eq!(set_names(&s, set).0, "Component 1");
    assert_eq!(names_by_x(&s, set), ["Size=Small", "Size=Large", "Size=Medium"]);
}

#[test]
fn create_set_with_one_shared_name_names_the_set_and_makes_default_variants() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["Card", "Card", "Card"], false);
    let out = s.execute("component.createSet", &json!({"ids": frames})).unwrap();
    let set = id_of(&out["id"]).unwrap();
    let (name, kids) = set_names(&s, set);
    assert_eq!(name, "Card");
    assert_eq!(kids, ["Property 1=Default", "Property 1=Default", "Property 1=Default"]);
}

#[test]
fn create_set_refuses_instances_and_leaves_the_document_alone() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["A", "B"], false);
    let c = s.execute("component.create", &json!({"ids": [frames[0]]})).unwrap();
    let comp = id_of(&c["id"]).unwrap();
    let inst = s.execute("instance.create", &json!({"component": comp})).unwrap();
    let inst = id_of(&inst["id"]).unwrap();
    let before = undo_len(&s);
    let e = s.execute("component.createSet", &json!({"ids": [inst, frames[1]]})).unwrap_err();
    assert!(matches!(e, crate::EngineError::Disabled(..)), "{e:?}");
    assert_eq!(undo_len(&s), before);
    assert!(matches!(s.doc().unwrap().node(frames[1]).unwrap().kind, NodeKind::Frame));
}

#[test]
fn create_set_refuses_a_target_inside_another_target_and_leaves_the_document_alone() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["Outer", "Inner"], false);
    s.execute("node.reparent", &json!({"ids": [frames[1]], "parent": frames[0]})).unwrap();
    let before = undo_len(&s);
    let e = s.execute("component.createSet", &json!({"ids": [frames[0], frames[1]]})).unwrap_err();
    assert!(matches!(e, crate::EngineError::Disabled(..)), "{e:?}");
    assert_eq!(undo_len(&s), before);
    let doc = s.doc().unwrap();
    assert!(matches!(doc.node(frames[0]).unwrap().kind, NodeKind::Frame));
    assert!(matches!(doc.node(frames[1]).unwrap().kind, NodeKind::Frame));
}

/// Every node's id, parent, name and kind, to compare a document before and after a refused command.
fn snapshot(s: &Session) -> Vec<String> {
    s.doc().unwrap().nodes().map(|n| format!("{:?}|{:?}|{}|{:?}", n.id, n.parent, n.name, n.kind)).collect()
}

/// A refused `component.createSet`: `Disabled`, no undo step, the document and the selection as they were.
fn assert_create_set_refused(s: &mut Session, ids: &[NodeId]) {
    let (before, undo, selection) = (snapshot(s), undo_len(s), s.selection());
    let e = s.execute("component.createSet", &json!({"ids": ids})).unwrap_err();
    assert!(matches!(e, crate::EngineError::Disabled(..)), "{e:?}");
    assert_eq!(undo_len(s), undo, "no undo step");
    assert_eq!(snapshot(s), before, "the document is unchanged");
    assert_eq!(s.selection(), selection, "the selection is unchanged");
}

/// Nothing to wrap is refused before anything is created.
#[test]
fn create_set_refuses_no_layers_and_leaves_the_document_alone() {
    let mut s = Session::new();
    named_frames(&mut s, &["A"], false);
    s.execute("select.set", &json!({"ids": []})).unwrap();
    assert_create_set_refused(&mut s, &[]);
}

/// One layer is allowed: a set of one variant, as many layers would make.
#[test]
fn create_set_with_one_layer_makes_a_one_variant_set() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["Solo"], false);
    let before = undo_len(&s);
    let out = s.execute("component.createSet", &json!({"ids": frames})).unwrap();
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let set = id_of(&out["id"]).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(set).unwrap().children.len(), 1);
    assert_eq!(names_by_x(&s, set), ["Property 1=Default"], "a lone layer shares its name with itself");
    assert!(matches!(doc.node(doc.node(set).unwrap().children[0]).unwrap().kind, NodeKind::Component { .. }));
    s.undo().unwrap();
    assert!(matches!(s.doc().unwrap().node(frames[0]).unwrap().kind, NodeKind::Frame));
}

/// Each refusal branch of `create_set`, with `can_create_set` agreeing with it.
#[test]
fn create_set_refuses_every_ineligible_selection_and_leaves_the_document_alone() {
    use crate::cmd::component::can_create_set;
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["A", "B", "C"], false);
    let comp = id_of(&s.execute("component.create", &json!({"ids": [frames[0]]})).unwrap()["id"]).unwrap();
    let inst = id_of(&s.execute("instance.create", &json!({"component": comp})).unwrap()["id"]).unwrap();
    let set_frames = named_frames(&mut s, &["V1", "V2"], false);
    let set = id_of(&s.execute("component.createSet", &json!({"ids": set_frames})).unwrap()["id"]).unwrap();
    // A layer inside the instance (its copy of the card's content).
    let in_inst = s.doc().unwrap().node(inst).unwrap().children.first().copied();
    // A library copy.
    let remote = {
        let doc = s.doc_mut().unwrap();
        let store = doc.ensure_library_store();
        let remote = doc.alloc_id();
        doc.insert(Node::new(remote, NodeKind::Frame, "Remote", 10.0, 10.0), store, None).unwrap();
        remote
    };
    let ok = frames[1];
    assert!(can_create_set(s.doc().unwrap(), &[ok, frames[2]]));
    assert!(!can_create_set(s.doc().unwrap(), &[]));
    let mut cases = vec![("instance", inst), ("library copy", remote), ("component", comp), ("component set", set)];
    if let Some(i) = in_inst {
        cases.push(("inside an instance", i));
    }
    for (what, bad) in cases {
        assert!(!can_create_set(s.doc().unwrap(), &[ok, bad]), "{what}: not offered");
        assert_create_set_refused(&mut s, &[ok, bad]);
        assert_create_set_refused(&mut s, &[bad]);
    }
}

/// Create component on a layer that already is a component or a component set is refused instead
/// of wrapping it in a second main (#892), and isn't offered; other selections still are.
#[test]
fn create_component_refuses_a_component_or_set_already_made() {
    use crate::cmd::component::can_create;
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["A", "B", "C"], false);
    let comp = id_of(&s.execute("component.create", &json!({"ids": [frames[0]]})).unwrap()["id"]).unwrap();
    let set_frames = named_frames(&mut s, &["V1", "V2"], false);
    let set = id_of(&s.execute("component.createSet", &json!({"ids": set_frames})).unwrap()["id"]).unwrap();
    let variant = s.doc().unwrap().node(set).unwrap().children[0];
    assert!(can_create(s.doc().unwrap(), &[frames[1]]));
    assert!(can_create(s.doc().unwrap(), &[comp, frames[1]]), "several layers are still wrapped in one");
    assert!(!can_create(s.doc().unwrap(), &[]));
    for (what, ids) in [("component", vec![comp]), ("same component twice", vec![comp, comp]), ("set", vec![set]), ("variant", vec![variant])] {
        assert!(!can_create(s.doc().unwrap(), &ids), "{what}: not offered");
        let before = s.doc().unwrap().node_count();
        let err = s.execute("component.create", &json!({"ids": ids})).unwrap_err();
        assert!(matches!(err, crate::EngineError::Disabled(..)), "{what}: {err:?}");
        assert_eq!(s.doc().unwrap().node_count(), before, "{what}: nothing wrapped");
    }
    // Create multiple components makes one of each layer: not offered, and refused, once one is a component.
    use crate::cmd::component::can_create_multiple;
    assert!(can_create_multiple(s.doc().unwrap(), &[frames[1], frames[2]]));
    assert!(!can_create_multiple(s.doc().unwrap(), &[]));
    assert!(!can_create_multiple(s.doc().unwrap(), &[comp, frames[1]]));
    let before = s.doc().unwrap().node_count();
    assert!(s.execute("component.createMultiple", &json!({"ids": [frames[1], comp]})).is_err());
    assert_eq!(s.doc().unwrap().node_count(), before, "nothing made");
    assert!(matches!(s.doc().unwrap().node(frames[1]).unwrap().kind, NodeKind::Frame), "the layer before it is left as it was");
    // Made from the selection it leaves, a second Create component changes nothing either.
    s.set_selection(vec![comp]);
    assert!(s.execute("component.create", &json!({})).is_err());
    assert!(s.doc().unwrap().node(comp).unwrap().parent.is_some_and(|p| s.doc().unwrap().node(p).is_some_and(|n| n.is_page())));
}

/// A command that fails leaves no trace: the checks before the creation loop catch every
/// refusal the loop's own commands could hit, and `Session::execute` restores the document, the
/// selection and the undo stack on any error, so no half-made components can survive.
#[test]
fn a_failing_create_set_leaves_no_components_behind() {
    let mut s = Session::new();
    let frames = named_frames(&mut s, &["A", "B"], false);
    let (before, undo, selection) = (snapshot(&s), undo_len(&s), s.selection());
    let e = s.execute("component.createSet", &json!({"ids": [frames[0], NodeId(u64::MAX)]}));
    assert!(e.is_err());
    assert_eq!(undo_len(&s), undo);
    assert_eq!(snapshot(&s), before);
    assert_eq!(s.selection(), selection);
}

/// One variant of a tab bar: an auto layout root holding an "Inner" fill frame with an absolute
/// stretched "BG" and `tabs` flow children. Returns the component.
fn tabs_variant(s: &mut Session, name: &str, x: f64, root_w: f64, tabs: usize) -> NodeId {
    let root = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": root_w, "height": 100, "name": name})));
    ex(s, "node.set", json!({"id": root, "props": {"layout": "horizontal", "padding": 10, "mainAlign": "center"}}));
    let inner_w = root_w - 20.0;
    let inner = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": inner_w, "height": 80, "parent": root, "name": "Inner"})));
    ex(s, "node.set", json!({"id": inner, "props": {"layout": "horizontal", "sizingH": "fill", "sizingV": "fixed", "gap": 0, "padding": 0}}));
    let bg = idv(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": inner_w, "height": 80, "parent": inner, "props": {"name": "BG"}})));
    ex(s, "node.set", json!({"id": bg, "props": {"absolute": true, "constraints": {"horizontal": "leftRight", "vertical": "topBottom"}}}));
    for t in 0..tabs {
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 60, "height": 80, "parent": inner, "props": {"name": format!("Tab{t}")}}));
    }
    idv(&ex(s, "component.create", json!({"ids": [root]})))
}

/// (root, inner, bg) widths and the bg's left edge of an instance of a [`tabs_variant`].
fn tabs_geometry(s: &Session, inst: NodeId) -> (f64, f64, f64, f64) {
    let inner = kids(s, inst).into_iter().find(|c| node(s, *c).name == "Inner").unwrap();
    let bg = kids(s, inner).into_iter().find(|c| node(s, *c).name == "BG").unwrap();
    let [.., x, _] = node(s, bg).transform.as_coeffs();
    (node(s, inst).width, node(s, inner).width, node(s, bg).width, x)
}

#[test]
fn switching_variants_re_lays_out_stretched_children_like_a_fresh_instance() {
    let mut s = Session::new();
    let narrow = tabs_variant(&mut s, "Tabs=2", 0.0, 200.0, 2);
    let wide = tabs_variant(&mut s, "Tabs=4", 300.0, 400.0, 4);
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": [narrow, wide]})));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": set, "x": 0, "y": 300})));
    assert_eq!(component_of(&s, i), narrow, "the top-left variant is the default");
    // Growing: switching to the wider variant lays out like an instance made from it directly.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Tabs": "4"}}));
    let direct = idv(&ex(&mut s, "instance.create", json!({"component": wide, "x": 500, "y": 300})));
    assert_eq!(tabs_geometry(&s, i), tabs_geometry(&s, direct), "switched matches a fresh wide instance");
    let (_, inner, bg, x) = tabs_geometry(&s, i);
    assert_eq!((bg, x), (inner, 0.0), "the stretched background exactly fits its frame");
    // Shrinking back: same, the other way.
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Tabs": "2"}}));
    let direct = idv(&ex(&mut s, "instance.create", json!({"component": narrow, "x": 500, "y": 500})));
    assert_eq!(tabs_geometry(&s, i), tabs_geometry(&s, direct), "switched matches a fresh narrow instance");
    let (_, inner, bg, x) = tabs_geometry(&s, i);
    assert_eq!((bg, x), (inner, 0.0), "the stretched background exactly fits its frame");
    healthy(&s);
}
