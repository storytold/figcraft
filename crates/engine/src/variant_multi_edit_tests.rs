//! Editing matching layers in all variants together (`component.multiEditVariants`).

use serde_json::json;

use crate::Session;
use crate::components::tests::{ex, fill, healthy, idv, kids, node};
use figcraft_doc::NodeId;

/// A set of three variants: "Size=S" and "Size=L" each with a "Bg" rectangle and a "Label" text
/// (placed differently), "Size=XL" with a "Bg" only. Returns the variants.
fn set(s: &mut Session) -> [NodeId; 3] {
    let mut variants = Vec::new();
    for (k, size) in ["S", "L", "XL"].into_iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": {"name": "Bg", "fill": "#eeeeee"}}));
        if size != "XL" {
            let props = json!({"name": "Label", "fill": "#222222"});
            ex(s, "text.create", json!({"text": size, "x": 10 + 20 * k, "y": 10, "parent": f, "props": props}));
        }
        variants.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    [variants[0], variants[1], variants[2]]
}

fn layer(s: &Session, variant: NodeId, name: &str) -> NodeId {
    kids(s, variant).into_iter().find(|c| node(s, *c).name == name).unwrap()
}

fn x(s: &Session, id: NodeId) -> f64 {
    node(s, id).transform.translation().x
}

#[test]
fn an_edit_reaches_the_matching_layer_in_every_variant_in_one_step() {
    let mut s = Session::new();
    let [small, large, xl] = set(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": large, "x": 0, "y": 200})));
    assert_eq!(ex(&mut s, "component.multiEditVariants", json!({}))["on"], true);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let bg_l = layer(&s, large, "Bg");
    let xl_before = s.doc().unwrap().subtree(xl).into_iter().map(|id| node(&s, id)).collect::<Vec<_>>();
    let (chars_l, x_l) = (node(&s, label_l).kind.text().unwrap().characters.clone(), x(&s, label_l));
    let steps = s.ds().unwrap().history.undo.len();

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#ff0000"}}));
    assert_eq!(fill(&s, label_l), fill(&s, label_s), "the other variant's Label took the fill");
    assert_eq!(node(&s, label_l).kind.text().unwrap().characters, chars_l, "only the edited field went over");
    assert_eq!(x(&s, label_l), x_l, "its place stays its own");
    assert_eq!(fill(&s, bg_l), "EEEEEE", "other layers are left alone");
    let xl_after = s.doc().unwrap().subtree(xl).into_iter().map(|id| node(&s, id)).collect::<Vec<_>>();
    assert_eq!(xl_after, xl_before, "a variant without a Label is left alone");
    let copy = kids(&s, i).into_iter().find(|c| node(&s, *c).name == "Label").unwrap();
    assert_eq!(fill(&s, copy), fill(&s, label_s), "instances of the other variant follow");
    healthy(&s);
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");

    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(fill(&s, label_l), "222222", "undo takes back every variant's edit");
    assert_eq!(fill(&s, label_s), "222222");
}

#[test]
fn a_move_goes_to_each_matching_layer_from_where_it_is() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let (xs, xl) = (x(&s, label_s), x(&s, label_l));
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"x": xs + 5.0}}));
    assert!((x(&s, label_l) - (xl + 5.0)).abs() < 1e-9, "moved by the same amount, not to the same place");
}

#[test]
fn a_drag_on_the_canvas_reaches_the_other_variants_once_per_gesture() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let xl = x(&s, label_l);
    let steps = s.ds().unwrap().history.undo.len();
    s.begin_interaction("Move").unwrap();
    // Each frame of a drag starts again from where the gesture began.
    for dx in [3.0, 10.0] {
        s.preview(|d, _| {
            let n = d.node_mut(label_s).unwrap();
            n.transform = figcraft_geom::Affine::translate((dx, 0.0)) * n.transform;
            Ok(())
        })
        .unwrap();
    }
    s.commit_interaction().unwrap();
    assert!((x(&s, label_l) - (xl + 10.0)).abs() < 1e-9, "the other Label moved with the last frame, not with every frame");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1);
}

#[test]
fn with_the_mode_off_edits_stay_in_their_variant() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    assert_eq!(ex(&mut s, "component.multiEditVariants", json!({}))["on"], false);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#ff0000"}}));
    assert_ne!(fill(&s, label_l), fill(&s, label_s));
}

/// Select `ids`, then what Q selects in a design file (`select.matchingVariants`).
fn select_in_variants(s: &mut Session, ids: &[NodeId]) -> Vec<NodeId> {
    ex(s, "select.set", json!({"ids": ids}));
    ex(s, "select.matchingVariants", json!({}));
    s.selection()
}

/// Select `ids`, then what Select matching layers selects (`select.matching`).
fn select_matching(s: &mut Session, ids: &[NodeId]) -> Vec<NodeId> {
    ex(s, "select.set", json!({"ids": ids}));
    ex(s, "select.matching", json!({}));
    s.selection()
}

#[test]
fn select_matching_in_a_variant_selects_its_counterparts_in_the_set_only() {
    let mut s = Session::new();
    let [small, large, xl] = set(&mut s);
    // An instance's copy of the Label and a loose layer of the same name and type aren't in the set.
    let i = idv(&ex(&mut s, "instance.create", json!({"component": large, "x": 0, "y": 200})));
    let loose = idv(&ex(&mut s, "text.create", json!({"text": "x", "x": 0, "y": 400, "props": {"name": "Label"}})));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let sel = select_in_variants(&mut s, &[label_l]);
    assert!(sel.contains(&label_l) && sel.contains(&label_s), "the Label of every variant that has one");
    let copy = kids(&s, i).into_iter().find(|c| node(&s, *c).name == "Label").unwrap();
    assert!(!sel.contains(&copy) && !sel.contains(&loose), "nothing outside the set");
    assert!(sel.iter().all(|id| !s.doc().unwrap().subtree(xl).contains(id)), "a variant without a Label adds nothing");

    // Several layers: each one's counterparts.
    let (bg_s, bg_l, bg_xl) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"), layer(&s, xl, "Bg"));
    let sel = select_in_variants(&mut s, &[bg_s, label_s]);
    for id in [bg_s, bg_l, bg_xl, label_s, label_l] {
        assert!(sel.contains(&id), "{id:?} is selected");
    }
    assert_eq!(sel.len(), 5);

    // One edit then reaches them all, with the mode off.
    ex(&mut s, "node.set", json!({"ids": sel, "props": {"fill": "#ff0000"}}));
    assert!([bg_l, bg_xl, label_l].iter().all(|id| fill(&s, *id) == fill(&s, bg_s)));
}

/// A set of variants built by `fill`, which puts layers in each variant frame (named by its size).
fn sized_set(s: &mut Session, sizes: &[&str], fill: impl Fn(&mut Session, NodeId, &str)) -> Vec<NodeId> {
    let mut variants = Vec::new();
    for (k, size) in sizes.iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        fill(s, f, size);
        variants.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    variants
}

#[test]
fn select_matching_pairs_unnamed_texts_by_style_whatever_they_read() {
    let mut s = Session::new();
    let variants = sized_set(&mut s, &["Idle", "Busy"], |s, f, size| {
        let text = if size == "Idle" { "Save" } else { "Saving…" };
        ex(s, "text.create", json!({"text": text, "x": 10, "y": 10, "parent": f}));
        // A bigger unnamed text beside it is another layer.
        ex(s, "text.create", json!({"text": size, "x": 60, "y": 10, "parent": f, "props": {"fontSize": 30}}));
    });
    let small = |s: &Session, v: NodeId| kids(s, v).into_iter().find(|c| node(s, *c).kind.text().is_some_and(|t| t.style.font_size < 30.0)).unwrap();
    let (save, saving) = (small(&s, variants[0]), small(&s, variants[1]));
    assert_ne!(node(&s, save).name, node(&s, saving).name, "each is named by what it reads");
    let sel = select_in_variants(&mut s, &[save]);
    assert_eq!(sel, [save, saving], "the other variant's text of the same style, not the bigger one");
}

#[test]
fn select_matching_ranks_same_style_unnamed_texts_by_where_they_sit_not_their_stacking() {
    let mut s = Session::new();
    // A heading above a subtitle in both variants, made in the opposite order in the second.
    let variants = sized_set(&mut s, &["A", "B"], |s, f, size| {
        let lines = if size == "A" { [("Title", 5), ("Sub", 25)] } else { [("More text", 25), ("Heading", 5)] };
        for (text, y) in lines {
            ex(s, "text.create", json!({"text": text, "x": 10, "y": y, "parent": f}));
        }
    });
    let top = |s: &Session, v: NodeId| kids(s, v).into_iter().min_by(|a, b| y_of(s, *a).total_cmp(&y_of(s, *b))).unwrap();
    let (title, heading) = (top(&s, variants[0]), top(&s, variants[1]));
    assert_ne!(kids(&s, variants[0]).iter().position(|c| *c == title), kids(&s, variants[1]).iter().position(|c| *c == heading));
    assert_eq!(select_in_variants(&mut s, &[title]), [title, heading], "the text on top matches the text on top");
}

#[test]
fn select_matching_pairs_an_unnamed_text_with_the_one_where_it_sits_when_a_variant_leaves_one_out() {
    let mut s = Session::new();
    // A heading above a body text; the second variant has the body text only, where it was.
    let variants = sized_set(&mut s, &["A", "B"], |s, f, size| {
        if size == "A" {
            ex(s, "text.create", json!({"text": "Heading", "x": 10, "y": 5, "parent": f}));
        }
        ex(s, "text.create", json!({"text": format!("Body {size}"), "x": 10, "y": 25, "parent": f}));
    });
    let lowest = |s: &Session, v: NodeId| kids(s, v).into_iter().max_by(|a, b| y_of(s, *a).total_cmp(&y_of(s, *b))).unwrap();
    let (body_a, body_b) = (lowest(&s, variants[0]), lowest(&s, variants[1]));
    assert_eq!(select_in_variants(&mut s, &[body_b]), [body_b, body_a], "the body text, not the heading above it");
    let heading = kids(&s, variants[0]).into_iter().find(|c| *c != body_a).unwrap();
    assert_eq!(select_in_variants(&mut s, &[heading]), [heading], "the heading has no match: the body text it would take is the body's");
}

#[test]
fn select_matching_keeps_unnamed_texts_in_order_when_a_variant_shifts_them_together() {
    let mut s = Session::new();
    // A heading above a body text; the second variant moves both down by one row, so its heading
    // sits exactly where the first variant's body does.
    let variants = sized_set(&mut s, &["A", "B"], |s, f, size| {
        let shift = if size == "A" { 0 } else { 20 };
        ex(s, "text.create", json!({"text": format!("Heading {size}"), "x": 10, "y": shift, "parent": f}));
        ex(s, "text.create", json!({"text": format!("Body {size}"), "x": 10, "y": 20 + shift, "parent": f}));
    });
    let by_y = |s: &Session, v: NodeId| {
        let mut k = kids(s, v);
        k.sort_by(|a, b| y_of(s, *a).total_cmp(&y_of(s, *b)));
        k
    };
    let (a, b) = (by_y(&s, variants[0]), by_y(&s, variants[1]));
    assert!(y_of(&s, b[0]) > y_of(&s, a[0]) + 10.0, "the second variant's rows moved down");
    assert_eq!(select_in_variants(&mut s, &[a[0]]), [a[0], b[0]], "heading to heading, not to the body now in its place");
    assert_eq!(select_in_variants(&mut s, &[a[1]]), [a[1], b[1]], "body to body");
    assert_eq!(select_in_variants(&mut s, &[b[0]]), [b[0], a[0]], "and back");
}

#[test]
fn select_matching_pairs_unnamed_texts_by_their_x_and_y_whatever_their_width() {
    let mut s = Session::new();
    // The first variant's short label is a long one in the second, from the same x and y; another
    // label of the same style sits just below it there.
    let variants = sized_set(&mut s, &["A", "B"], |s, f, size| {
        let text = if size == "A" { "Go" } else { "Go on to the very next step of this" };
        let t = idv(&ex(s, "text.create", json!({"text": text, "x": 0, "y": 0, "parent": f})));
        ex(s, "node.set", json!({"id": t, "props": {"width": if size == "A" { 20 } else { 100 }}}));
        if size == "B" {
            ex(s, "text.create", json!({"text": "x", "x": 0, "y": 18, "parent": f}));
        }
    });
    let at_top = |s: &Session, v: NodeId| kids(s, v).into_iter().find(|c| y_of(s, *c) < 1.0).unwrap();
    let (go, long) = (at_top(&s, variants[0]), at_top(&s, variants[1]));
    assert!(node(&s, long).width > node(&s, go).width + 60.0, "the label is far wider");
    assert_eq!(select_in_variants(&mut s, &[go]), [go, long], "the label at the same x and y, however wide it grew");
}

#[test]
fn select_matching_reaches_through_a_main_component_made_inside_a_variant() {
    let mut s = Session::new();
    let variants = sized_set(&mut s, &["A", "B"], |s, f, _| {
        let badge = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": f, "name": "Badge"})));
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 8, "height": 8, "parent": badge, "props": {"name": "Dot"}}));
        ex(s, "component.create", json!({"ids": [badge]}));
    });
    let [badge_a, badge_b] = [0, 1].map(|k| layer(&s, variants[k], "Badge"));
    let [dot_a, dot_b] = [badge_a, badge_b].map(|b| layer(&s, b, "Dot"));
    assert_eq!(select_in_variants(&mut s, &[dot_a]), [dot_a, dot_b], "a layer in the nested main");
    assert_eq!(select_in_variants(&mut s, &[badge_a]), [badge_a, badge_b], "the nested main itself");
}

fn y_of(s: &Session, id: NodeId) -> f64 {
    node(s, id).transform.translation().y
}

#[test]
fn select_matching_leaves_out_an_unnamed_text_with_other_letter_spacing() {
    let mut s = Session::new();
    let variants = sized_set(&mut s, &["A", "B"], |s, f, size| {
        let t = idv(&ex(s, "text.create", json!({"text": size, "x": 10, "y": 10, "parent": f})));
        if size == "B" {
            ex(s, "node.set", json!({"id": t, "props": {"letterSpacing": 3}}));
        }
    });
    let a = kids(&s, variants[0])[0];
    assert_eq!(select_in_variants(&mut s, &[a]), [a], "same font and size, other letter spacing: another style");
}

#[test]
fn select_matching_leaves_out_a_layer_of_another_kind_under_the_same_name() {
    let mut s = Session::new();
    let variants = sized_set(&mut s, &["S", "M", "L"], |s, f, size| {
        let shape = if size == "M" { "shape.ellipse" } else { "shape.rectangle" };
        ex(s, shape, json!({"x": 0, "y": 0, "width": 20, "height": 20, "parent": f, "props": {"name": "Icon"}}));
    });
    let [s_icon, m_icon, l_icon] = [0, 1, 2].map(|k| layer(&s, variants[k], "Icon"));
    let sel = select_in_variants(&mut s, &[s_icon]);
    assert!(sel.contains(&l_icon) && !sel.contains(&m_icon), "the rectangles only: {sel:?}");
    // So every selected layer takes a corner radius.
    ex(&mut s, "node.set", json!({"ids": sel, "props": {"cornerRadius": 6}}));
    assert_eq!(node(&s, l_icon).corners, node(&s, s_icon).corners);
}

#[test]
fn select_matching_pairs_the_label_of_each_variant_and_q_wants_a_layer_inside_a_variant() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let loose = idv(&ex(&mut s, "text.create", json!({"text": "x", "x": 0, "y": 400, "props": {"name": "Label"}})));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    // Select matching layers: the Label of each variant, whatever the variant is called; the loose
    // Label sits elsewhere and matches only top-level Labels.
    let sel = select_matching(&mut s, &[label_l]);
    assert!(sel.contains(&label_s) && sel.contains(&label_l) && !sel.contains(&loose), "{sel:?}");
    assert_eq!(select_matching(&mut s, &[loose]), [loose]);
    // Q: a variant itself, or a layer outside variants, is no layer inside a variant.
    for from in [small, loose] {
        ex(&mut s, "select.set", json!({"ids": [from]}));
        assert!(s.execute("select.matchingVariants", &json!({})).is_err());
        assert_eq!(s.selection(), [from], "the selection stays");
    }
}

fn text(s: &Session, id: NodeId) -> figcraft_doc::TextData {
    node(s, id).kind.text().unwrap().clone()
}

#[test]
fn only_the_field_edited_goes_over_and_the_rest_stays_each_variants_own() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"stroke": "#000000", "strokeWeight": 1, "strokeAlign": "outside", "dashes": [4, 2]}}));
    ex(&mut s, "node.set", json!({"id": label_l, "props": {"letterSpacing": 3}}));
    let (stroke_l, spacing_l) = (node(&s, bg_l).stroke, text(&s, label_l).style.letter_spacing);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"strokeWeight": 5}}));
    let stroke = node(&s, bg_l).stroke;
    assert_eq!(stroke.weight, node(&s, bg_s).stroke.weight, "the weight went over");
    assert_eq!((stroke.align, stroke.dashes), (stroke_l.align, stroke_l.dashes), "its alignment and dashes are its own");

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fontSize": 30}}));
    assert_eq!(text(&s, label_l).style.font_size, text(&s, label_s).style.font_size, "the size went over");
    assert_eq!(text(&s, label_l).style.letter_spacing, spacing_l, "its letter spacing is its own");
}

#[test]
fn a_fill_goes_over_a_bound_fill_and_the_characters_own_fills() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "ink"}));
    ex(&mut s, "text.style", json!({"id": label_l, "start": 0, "end": 1, "textFills": ["#00ff00"]}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": "#ff0000"}}));
    assert_eq!(fill(&s, bg_l), "FF0000", "the variable no longer writes its colour back");
    assert!(node(&s, bg_l).bound.is_empty(), "the edit took the fill off the variable");

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#0000ff"}}));
    let t = text(&s, label_l);
    assert!(t.style.fills.is_none() && t.runs.iter().all(|r| r.style.fills.is_none()), "every character shows the layer's fill");
    assert_eq!(fill(&s, label_l), "0000FF");
}

#[test]
fn a_move_goes_along_the_parents_axes_whatever_the_counterparts_turn() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": label_l, "props": {"rotation": 90}}));
    let at = node(&s, label_l).transform.translation();
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let to = x(&s, label_s) + 5.0;
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"x": to}}));
    let now = node(&s, label_l).transform.translation();
    assert!((now.x - at.x - 5.0).abs() < 1e-9 && (now.y - at.y).abs() < 1e-9, "moved 5 to the right, not down: {at:?} to {now:?}");
}

#[test]
fn a_layer_of_another_type_at_the_same_path_takes_what_it_has() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let label_l = layer(&s, large, "Label");
    // In "Size=S" the Label is a rectangle.
    let label_s = layer(&s, small, "Label");
    ex(&mut s, "edit.delete", json!({"ids": [label_s]}));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 10, "parent": small, "props": {"name": "Label"}})));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"fill": "#ff00ff", "cornerRadius": 4}}));
    assert_eq!(fill(&s, label_l), "FF00FF");
    assert!(node(&s, label_l).kind.text().is_some(), "still a text");
    healthy(&s);
}

/// "Size=S" and "Size=L" each with an instance of an "Icon" component (a "Glyph" in it), and a
/// "Badge": a plain frame with a "Glyph" in S, an instance of Icon renamed Badge in L.
fn icon_set(s: &mut Session) -> [NodeId; 2] {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 300, "width": 20, "height": 20, "name": "Icon"})));
    ex(s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 16, "height": 16, "parent": f, "props": {"name": "Glyph", "fill": "#333333"}}));
    let icon = idv(&ex(s, "component.create", json!({"ids": [f]})));
    let mut variants = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let v = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        ex(s, "instance.create", json!({"component": icon, "x": 0, "y": 0, "parent": v}));
        if k == 0 {
            let b = idv(&ex(s, "frame.create", json!({"x": 40, "y": 0, "width": 20, "height": 20, "parent": v, "name": "Badge"})));
            ex(s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 16, "height": 16, "parent": b, "props": {"name": "Glyph"}}));
        } else {
            let b = idv(&ex(s, "instance.create", json!({"component": icon, "x": 40, "y": 0, "parent": v})));
            ex(s, "node.set", json!({"id": b, "props": {"name": "Badge"}}));
        }
        variants.push(idv(&ex(s, "component.create", json!({"ids": [v]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    [variants[0], variants[1]]
}

#[test]
fn detaching_an_instance_stays_in_its_variant() {
    let mut s = Session::new();
    let [small, large] = icon_set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let icon_s = layer(&s, small, "Icon");
    ex(&mut s, "component.detach", json!({"ids": [icon_s]}));
    let other = node(&s, layer(&s, large, "Icon"));
    assert!(matches!(other.kind, figcraft_doc::NodeKind::Instance { .. }), "the other variant's Icon is still an instance");
    healthy(&s);
}

/// "Size=S" and "Size=L", each with what `build` puts in it (given the variant frame and its
/// index) before the frames become variants of one set.
fn set_of(s: &mut Session, build: impl Fn(&mut Session, NodeId, usize)) -> [NodeId; 2] {
    let mut variants = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let v = idv(&ex(s, "frame.create", json!({"x": k as f64 * 300.0, "y": 0, "width": 200, "height": 100, "name": format!("Size={size}")})));
        build(s, v, k);
        variants.push(idv(&ex(s, "component.create", json!({"ids": [v]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    [variants[0], variants[1]]
}

#[test]
fn detaching_a_scaled_instance_leaves_the_other_variants_bindings_alone() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "Round", "type": "number", "value": 4}));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 20, "height": 20, "name": "Icon"})));
    let glyph = idv(&ex(&mut s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 16, "height": 16, "parent": f, "props": {"name": "Glyph"}})));
    ex(&mut s, "variable.bind", json!({"ids": [glyph], "field": "cornerRadius", "variable": "Round"}));
    let icon = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let [small, large] = set_of(&mut s, |s, v, _| {
        let i = idv(&ex(s, "instance.create", json!({"component": icon, "x": 0, "y": 0, "parent": v})));
        ex(s, "transform.scale", json!({"ids": [i], "factor": 0.5}));
    });
    let glyph_l = layer(&s, layer(&s, large, "Icon"), "Glyph");
    assert!(node(&s, glyph_l).bound.contains_key("cornerRadius"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let icon_s = layer(&s, small, "Icon");
    ex(&mut s, "component.detach", json!({"ids": [icon_s]}));
    assert!(node(&s, layer(&s, layer(&s, small, "Icon"), "Glyph")).bound.is_empty(), "the detached copy baked its radius");
    assert!(node(&s, glyph_l).bound.contains_key("cornerRadius"), "the other variant's instance keeps its binding");
    healthy(&s);
}

#[test]
fn a_new_colour_replaces_the_counterparts_whatever_it_was() {
    let mut s = Session::new();
    let [small, large, xl] = set(&mut s);
    let (bg_s, bg_l, bg_xl) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"), layer(&s, xl, "Bg"));
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": "#000000"}}));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"fill": "#00ff00"}}));
    ex(&mut s, "node.set", json!({"id": bg_xl, "props": {"fills": []}}));
    let small_label = layer(&s, small, "Label");
    let large_label = layer(&s, large, "Label");
    {
        use figcraft_color::{Color, Gradient, GradientKind, Paint};
        let gradient = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::from_hex("#00ff00").unwrap()));
        s.ds_mut().unwrap().doc_mut().node_mut(large_label).unwrap().fills = vec![gradient];
    }
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": "#ff0000"}}));
    assert_eq!(fill(&s, bg_l), "FF0000", "green becomes red, not yellow");
    assert_eq!(fill(&s, bg_xl), "FF0000", "a layer without a fill takes the new one");

    ex(&mut s, "node.set", json!({"id": small_label, "props": {"fill": "#0000ff"}}));
    assert_eq!(fill(&s, large_label), "0000FF", "a gradient gives way to the new colour");
}

#[test]
fn a_paint_changed_into_another_kind_goes_over_whole() {
    use figcraft_color::{Color, Gradient, GradientKind, Paint, PaintKind};
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let gradient = Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::from_hex("#00ff00").unwrap()));
    s.begin_interaction("Fill").unwrap();
    s.preview(|d, _| {
        d.node_mut(bg_s).unwrap().fills = vec![gradient.clone()];
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    assert!(matches!(node(&s, bg_l).fills[0].kind, PaintKind::Gradient { .. }), "the solid fill became the gradient");
    assert_eq!(node(&s, bg_l).fills, node(&s, bg_s).fills);

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": "#0000ff"}}));
    assert_eq!(fill(&s, bg_l), "0000FF", "the gradient became the solid fill");
}

#[test]
fn a_binding_replaces_or_drops_the_counterparts_under_another_name_of_the_field() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "paper", "type": "color", "value": "#fafafa"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fills/0/color", "variable": "paper"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "ink"}));
    let bound = node(&s, bg_l).bound;
    assert_eq!(bound.len(), 1, "one binding for the one paint: {bound:?}");
    assert_eq!(bound.values().next(), node(&s, bg_s).bound.values().next());
    assert_eq!(fill(&s, bg_l), "111111");

    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": null}));
    assert!(node(&s, bg_l).bound.is_empty(), "{:?}", node(&s, bg_l).bound);
}

#[test]
fn a_width_makes_an_auto_width_counterpart_fixed() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    // The source is fixed-width already: only its width changes.
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"width": 80}}));
    let auto = text(&s, label_l).auto_resize;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"width": 100}}));
    assert_eq!(node(&s, label_l).width, 100.0, "the width stuck");
    assert_ne!(text(&s, label_l).auto_resize, auto, "no longer auto width");
}

#[test]
fn a_resized_frame_places_the_counterparts_children_by_their_constraints_once() {
    let mut s = Session::new();
    // The Cards are 100 and 80 wide, each Dot 10 from its right edge.
    let [small, large] = set_of(&mut s, |s, v, k| {
        let w = 100 - 20 * k as i64;
        let card = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": w, "height": 50, "parent": v, "name": "Card"})));
        let props = json!({"name": "Dot", "constraints": {"horizontal": "right"}});
        ex(s, "shape.rectangle", json!({"x": w - 20, "y": 0, "width": 10, "height": 10, "parent": card, "props": props}));
    });
    let (card_s, card_l) = (layer(&s, small, "Card"), layer(&s, large, "Card"));
    let dot_l = layer(&s, card_l, "Dot");
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": card_s, "props": {"width": 150}}));
    assert_eq!(node(&s, card_l).width, 150.0);
    assert!((x(&s, dot_l) - 130.0).abs() < 1e-9, "still 10 from the right edge, at {}", x(&s, dot_l));
}

#[test]
fn moving_a_point_leaves_the_counterparts_path_and_box_alone() {
    let mut s = Session::new();
    let [small, large] = set_of(&mut s, |s, v, k| {
        let x = 10.0 + 20.0 * k as f64;
        ex(s, "vector.create", json!({"points": [[x, 10.0], [x + 40.0, 10.0], [x + 20.0, 50.0]], "closed": true, "parent": v, "name": "Icon"}));
    });
    let (icon_s, icon_l) = (layer(&s, small, "Icon"), layer(&s, large, "Icon"));
    let before = node(&s, icon_l);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    s.begin_interaction("Move point").unwrap();
    s.preview(|d, _| {
        if let figcraft_doc::NodeKind::Vector { network } = &mut d.node_mut(icon_s).unwrap().kind {
            // The right-most point goes further right: the box grows.
            let p = network.vertices.iter_mut().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            p.x += 30.0;
        }
        crate::vectoredit::refit(d, icon_s)?;
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    assert!(node(&s, icon_s).width > before.width, "the edited vector's box grew");
    assert_eq!(node(&s, icon_l), before, "the other vector is as it was");
}

/// "Size=S" and "Size=L" each with a straight "Line" vector; with vector edit mode on the "Size=S"
/// one, `edit` changes its points as a drag of points does. Returns the two lines, the "Size=L" one
/// before the edit and the "Size=S" one after it.
fn edit_points(edit: impl Fn(&mut figcraft_doc::VectorNetwork)) -> (figcraft_doc::Node, figcraft_doc::Node, figcraft_doc::Node) {
    let mut s = Session::new();
    let [small, large] = set_of(&mut s, |s, v, k| {
        let x = 10.0 + 20.0 * k as f64;
        ex(s, "vector.create", json!({"points": [[x, 10.0], [x + 40.0, 10.0]], "closed": false, "parent": v, "name": "Line"}));
    });
    let (line_s, line_l) = (layer(&s, small, "Line"), layer(&s, large, "Line"));
    let before = node(&s, line_l);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::vectoredit::begin(&mut s, line_s).unwrap();
    s.begin_interaction("Move points").unwrap();
    s.preview(|d, _| {
        if let figcraft_doc::NodeKind::Vector { network } = &mut d.node_mut(line_s).unwrap().kind {
            edit(network);
        }
        crate::vectoredit::refit(d, line_s)?;
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    (node(&s, line_l), before, node(&s, line_s))
}

#[test]
fn moving_a_straight_lines_end_leaves_the_counterpart_alone() {
    // The line twice as long is also what doubling its width makes.
    let (other, before, edited) = edit_points(|net| {
        let end = net.vertices.iter_mut().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        end.x += 40.0;
    });
    assert!(edited.width > before.width, "the edited line grew");
    assert_eq!(other, before, "the other line is as it was");
}

#[test]
fn moving_all_points_leaves_the_counterpart_in_place() {
    let (other, before, edited) = edit_points(|net| net.vertices.iter_mut().for_each(|p| p.x += 15.0));
    assert_ne!(edited.transform, before.transform, "the edited line moved");
    assert_eq!(other, before, "the other line stayed");
}

#[test]
fn a_new_path_leaves_the_counterpart_alone() {
    // The same straight line, twice as long: what doubling its width also makes. Set with nested
    // or flat properties, or repeated.
    for form in ["props", "flat", "repeat"] {
        let mut s = Session::new();
        let [small, large] = set_of(&mut s, |s, v, k| {
            let x = 10.0 + 20.0 * k as f64;
            ex(s, "vector.create", json!({"points": [[x, 10.0], [x + 40.0, 10.0]], "closed": false, "parent": v, "name": "Line"}));
        });
        let (line_s, line_l) = (layer(&s, small, "Line"), layer(&s, large, "Line"));
        let before = node(&s, line_l);
        let (nested, flat) = (json!({"id": line_s, "props": {"path": "M 0 0 L 80 0"}}), json!({"id": line_s, "path": "M 0 0 L 80 0"}));
        if form == "repeat" {
            ex(&mut s, "node.set", nested);
            ex(&mut s, "edit.undo", json!({}));
            ex(&mut s, "component.multiEditVariants", json!({"on": true}));
            ex(&mut s, "edit.repeat", json!({}));
        } else {
            ex(&mut s, "component.multiEditVariants", json!({"on": true}));
            ex(&mut s, "node.set", if form == "flat" { flat } else { nested });
        }
        assert!(node(&s, line_s).width > before.width, "{form}: the edited line grew");
        assert_eq!(node(&s, line_l), before, "{form}: the other line is as it was");
    }
}

#[test]
fn dragging_one_corner_to_the_others_radius_leaves_the_counterparts_other_corners() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"cornerRadius": [0, 5, 5, 5]}}));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"cornerRadius": [1, 2, 3, 4]}}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    // The top-left corner's handle, dragged alone: the source's corners end up alike.
    s.begin_interaction("Corner").unwrap();
    s.preview_props(bg_s, &serde_json::Map::from_iter([("topLeftRadius".to_string(), json!(5))])).unwrap();
    s.commit_interaction().unwrap();
    assert_eq!(node(&s, bg_s).corners.radii, [5.0; 4]);
    assert_eq!(node(&s, bg_l).corners.radii, [5.0, 2.0, 3.0, 4.0], "only the top-left corner went over");
}

#[test]
fn binding_the_same_variable_again_leaves_the_counterparts_fill() {
    use figcraft_color::{Color, Paint};
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.bind", json!({"ids": [label_s, label_l], "field": "fill", "variable": "ink"}));
    {
        // The characters' fill edited after the binding, and the other Label's own opacity.
        let doc = s.ds_mut().unwrap().doc_mut();
        let mut faint = Paint::solid(Color::from_hex("#00ff00").unwrap());
        faint.opacity = 0.25;
        if let figcraft_doc::NodeKind::Text(t) = &mut doc.node_mut(label_s).unwrap().kind {
            t.style.fills = Some(vec![faint]);
        }
        doc.node_mut(label_l).unwrap().fills[0].opacity = 0.5;
    }
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "variable.bind", json!({"ids": [label_s], "field": "fill", "variable": "ink"}));
    assert_eq!(node(&s, label_s).fills[0].opacity, 0.25, "the characters' fill became the layer's");
    assert!(node(&s, label_l).bound.contains_key("fill"), "the other Label keeps its binding");
    assert_eq!(node(&s, label_l).fills[0].opacity, 0.5, "and its own opacity");
}

#[test]
fn binding_a_texts_fill_keeps_the_counterparts_own_opacity() {
    use figcraft_color::{Color, Paint};
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    {
        let doc = s.ds_mut().unwrap().doc_mut();
        let mut faint = Paint::solid(Color::from_hex("#00ff00").unwrap());
        faint.opacity = 0.25;
        if let figcraft_doc::NodeKind::Text(t) = &mut doc.node_mut(label_s).unwrap().kind {
            t.style.fills = Some(vec![faint]);
        }
        doc.node_mut(label_l).unwrap().fills[0].opacity = 0.5;
    }
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "variable.bind", json!({"ids": [label_s], "field": "fill", "variable": "ink"}));
    assert_eq!(node(&s, label_s).fills[0].opacity, 0.25, "the characters' fill became the layer's");
    assert!(node(&s, label_l).bound.contains_key("fill"));
    assert_eq!(node(&s, label_l).fills[0].opacity, 0.5, "its own opacity stays");
}

#[test]
fn the_radius_of_every_corner_reaches_every_corner() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"cornerRadius": [5, 0, 0, 0]}}));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"cornerRadius": [1, 2, 3, 4]}}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    // The top-left corner has the radius already: three corners change.
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"cornerRadius": 5}}));
    assert_eq!(node(&s, bg_l).corners.radii, [5.0; 4]);
}

/// A paint of opacity `opacity`.
fn faint(opacity: f32) -> figcraft_color::Paint {
    let mut p = figcraft_color::Paint::solid(figcraft_color::Color::from_hex("#00ff00").unwrap());
    p.opacity = opacity;
    p
}

#[test]
fn binding_the_same_variable_again_reaches_counterparts_bound_otherwise() {
    // The other Label bound to another variable, or with characters' fills of its own.
    for own_chars in [false, true] {
        let mut s = Session::new();
        let [small, large, _] = set(&mut s);
        let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
        ex(&mut s, "variable.createCollection", json!({"name": "T"}));
        ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
        ex(&mut s, "variable.create", json!({"collection": "T", "name": "paper", "type": "color", "value": "#fafafa"}));
        ex(&mut s, "variable.bind", json!({"ids": [label_s], "field": "fill", "variable": "ink"}));
        if !own_chars {
            ex(&mut s, "variable.bind", json!({"ids": [label_l], "field": "fill", "variable": "paper"}));
        }
        {
            let doc = s.ds_mut().unwrap().doc_mut();
            if let figcraft_doc::NodeKind::Text(t) = &mut doc.node_mut(label_s).unwrap().kind {
                t.style.fills = Some(vec![faint(0.25)]);
            }
            let other = doc.node_mut(label_l).unwrap();
            other.fills[0].opacity = 0.5;
            if let (true, figcraft_doc::NodeKind::Text(t)) = (own_chars, &mut other.kind) {
                t.style.fills = Some(vec![faint(0.4)]);
            }
        }
        ex(&mut s, "component.multiEditVariants", json!({"on": true}));
        ex(&mut s, "variable.bind", json!({"ids": [label_s], "field": "fill", "variable": "ink"}));
        let other = node(&s, label_l);
        assert_eq!(other.bound.get("fill"), node(&s, label_s).bound.get("fill"), "own characters: {own_chars}");
        assert_eq!(other.fills[0].opacity, if own_chars { 0.4 } else { 0.5 }, "its own opacity: own characters {own_chars}");
        assert!(text(&s, label_l).style.fills.is_none(), "its characters show the bound fill");
    }
}

#[test]
fn binding_a_layers_own_variable_again_reaches_counterparts_bound_to_another() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "paper", "type": "color", "value": "#fafafa"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "ink"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "paper"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    // The edited Bg is as it was: only the other one changes.
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "ink"}));
    assert_eq!(node(&s, bg_l).bound.get("fill"), node(&s, bg_s).bound.get("fill"));
    assert_eq!(fill(&s, bg_l), "111111");
}

#[test]
fn a_variable_bound_on_a_resized_frame_leaves_its_childrens_bindings() {
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    for name in ["ink", "paper", "dot S", "dot L"] {
        ex(&mut s, "variable.create", json!({"collection": "T", "name": name, "type": "color", "value": "#123456"}));
    }
    // Each Card's Dot keeps to the right edge and has a variable of its own.
    let [small, large] = set_of(&mut s, |s, v, k| {
        let card = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 50, "parent": v, "name": "Card"})));
        let props = json!({"name": "Dot", "constraints": {"horizontal": "right"}});
        let dot = idv(&ex(s, "shape.rectangle", json!({"x": 80, "y": 0, "width": 10, "height": 10, "parent": card, "props": props})));
        let var = ["dot S", "dot L"][k];
        ex(s, "variable.bind", json!({"ids": [dot], "field": "fill", "variable": var}));
    });
    let (card_s, card_l) = (layer(&s, small, "Card"), layer(&s, large, "Card"));
    let dot_l = layer(&s, card_l, "Dot");
    let own = node(&s, dot_l).bound;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": card_s, "props": {"width": 150, "fill": {"$var": "ink"}}}));
    assert_eq!(node(&s, card_l).bound.get("fill"), node(&s, card_s).bound.get("fill"), "the other Card took the variable");
    assert_eq!(node(&s, dot_l).bound, own, "the other Dot kept its own variable");
}

#[test]
fn a_librarys_style_and_variable_reach_the_other_variants() {
    let (mut s, path, id) = with_library("reach");
    let [small, large, xl] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "library.applyStyle", json!({"library": id, "style": "Brand", "ids": [bg_s]}));
    assert!(node(&s, bg_s).styles.fill.is_some());
    assert_eq!(node(&s, bg_l).styles.fill, node(&s, bg_s).styles.fill, "the other Bg has the style");
    assert_eq!(fill(&s, bg_l), "0000FF");
    assert_eq!(asset_counts(&s).0, 3, "the style counts once per Bg that took it");
    assert!(node(&s, layer(&s, xl, "Bg")).styles.fill.is_some());
    ex(&mut s, "library.bindVariable", json!({"library": id, "variable": "Accent", "field": "fill", "ids": [label_s]}));
    assert!(node(&s, label_s).bound.contains_key("fill"));
    assert_eq!(node(&s, label_l).bound.get("fill"), node(&s, label_s).bound.get("fill"), "the other Label has the variable");
    assert_eq!(asset_counts(&s), (3, 2), "and the variable once per Label");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(asset_counts(&s), (3, 0), "undo takes the variable's counts back");
    let _ = std::fs::remove_file(path);
}

/// A session with a library added that publishes a blue paint style "Brand" and colour variables
/// "Accent" and "42", the library's file and its id.
fn with_library(name: &str) -> (Session, std::path::PathBuf, serde_json::Value) {
    let mut lib = Session::new();
    let r = idv(&ex(&mut lib, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40, "props": {"fill": "#0000ff"}})));
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Brand", "from": r.0}));
    let coll = ex(&mut lib, "variable.createCollection", json!({"name": "Tokens"}));
    ex(&mut lib, "variable.create", json!({"name": "Accent", "type": "color", "collection": coll["id"], "value": "#0D99FF"}));
    ex(&mut lib, "variable.create", json!({"name": "42", "type": "color", "collection": coll["id"], "value": "#FF6600"}));
    ex(&mut lib, "library.publish", json!({}));
    let path = std::env::temp_dir().join(format!("figcraft-variant-multi-edit-{name}-{}.figcraft", std::process::id()));
    ex(&mut lib, "file.save", json!({"path": path.to_string_lossy()}));
    let mut s = Session::new();
    let id = ex(&mut s, "library.add", json!({"path": path.to_string_lossy()}))["id"].clone();
    (s, path, id)
}

/// How many layers the library's style and variable were applied to, by the file's count.
fn asset_counts(s: &Session) -> (u32, u32) {
    let of = |key: &str| s.doc().unwrap().libraries.asset_counts.iter().find(|c| c.key.starts_with(key)).map_or(0, |c| c.inserted);
    (of("S:"), of("VariableID:"))
}

#[test]
fn an_imported_library_style_replaces_the_counterparts_paint_and_binding() {
    let (mut s, path, id) = with_library("imported");
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    // The style is in the file already; the other Bg's paint is half transparent and bound.
    let other = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 10, "height": 10})));
    ex(&mut s, "library.applyStyle", json!({"library": id, "style": "Brand", "ids": [other.0]}));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "paper", "type": "color", "value": "#fafafa"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "paper"}));
    s.ds_mut().unwrap().doc_mut().node_mut(bg_l).unwrap().fills[0].opacity = 0.5;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "library.applyStyle", json!({"library": id, "style": "Brand", "ids": [bg_s]}));
    let (src, twin) = (node(&s, bg_s), node(&s, bg_l));
    assert!(src.styles.fill.is_some());
    assert_eq!(twin.styles.fill, src.styles.fill, "the other Bg keeps the style");
    assert_eq!(twin.fills, src.fills, "and shows the style's paint whole");
    assert!(!twin.bound.contains_key("fill"), "in place of its variable");
    let _ = std::fs::remove_file(path);
}

#[test]
fn creating_a_bound_layer_leaves_the_selected_variants_layers_alone() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "paper", "type": "color", "value": "#fafafa"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "ink"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "paper"}));
    let own = node(&s, bg_l).bound;
    s.set_selection(vec![bg_s]);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let props = json!({"fill": {"$var": "ink"}});
    ex(&mut s, "shape.rectangle", json!({"x": 300, "y": 300, "width": 10, "height": 10, "select": false, "props": props}));
    assert_eq!(node(&s, bg_l).bound, own, "the other Bg keeps its own variable");
}

#[test]
fn unbinding_reaches_counterparts_where_the_edited_layer_had_nothing_bound() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "ink"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": null}));
    assert!(node(&s, bg_l).bound.is_empty(), "{:?}", node(&s, bg_l).bound);
}

#[test]
fn a_fill_variable_beside_an_unbound_stroke_keeps_the_counterparts_stroke_opacity() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "veil", "type": "color", "value": "#11111180"}));
    ex(&mut s, "node.set", json!({"ids": [bg_s, bg_l], "props": {"stroke": "#000000", "strokeWeight": 1}}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s, bg_l], "field": "stroke", "variable": "veil"}));
    s.ds_mut().unwrap().doc_mut().node_mut(bg_l).unwrap().strokes[0].opacity = 0.5;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": {"$var": "ink"}, "boundVariables": {"stroke": null}}}));
    let (stroke_s, stroke_l) = (node(&s, bg_s).strokes[0].opacity, node(&s, bg_l).strokes[0].opacity);
    assert!(!node(&s, bg_l).bound.contains_key("stroke"), "the stroke let go of its variable");
    assert!(node(&s, bg_l).bound.contains_key("fill"), "the fill took the variable");
    assert!((stroke_l - stroke_s * 0.5).abs() < 1e-6, "half the edited layer's, as before: {stroke_l} against {stroke_s}");
}

#[test]
fn binding_a_translucent_colour_keeps_each_counterparts_own_opacity() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    s.ds_mut().unwrap().doc_mut().node_mut(bg_l).unwrap().fills[0].opacity = 0.5;
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "veil", "type": "color", "value": "#11111180"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let opacity = |s: &Session, id| node(s, id).fills[0].opacity;

    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "veil"}));
    assert!(node(&s, bg_l).bound.contains_key("fill"));
    assert_eq!(opacity(&s, bg_l), 0.5, "its own opacity stays");

    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": null}));
    assert!(node(&s, bg_l).bound.is_empty());
    assert!((opacity(&s, bg_l) - opacity(&s, bg_s) * 0.5).abs() < 1e-6, "half the edited layer's, as before: {}", opacity(&s, bg_l));
}

#[test]
fn one_corners_radius_leaves_the_counterparts_other_corners() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"cornerRadius": [1, 2, 3, 4]}}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"topLeftRadius": 9}}));
    assert_eq!(node(&s, bg_l).corners.radii, [9.0, 2.0, 3.0, 4.0], "only the top-left corner went over");
    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"cornerRadius": 5}}));
    assert_eq!(node(&s, bg_l).corners.radii, [5.0; 4], "the radius of every corner goes to every corner");
}

#[test]
fn corners_go_to_counterparts_as_far_as_they_take_them() {
    let mut s = Session::new();
    let [small, large] = set_of(&mut s, |s, v, k| {
        let at = json!({"x": 0, "y": 0, "width": 40, "height": 40, "parent": v, "props": {"name": "Shape"}});
        ex(s, if k == 0 { "shape.rectangle" } else { "shape.polygon" }, at);
        ex(s, "vector.create", json!({"points": [[60, 0], [100, 0], [80, 40]], "closed": true, "parent": v, "name": "Icon"}));
    });
    let (shape_s, shape_l) = (layer(&s, small, "Shape"), layer(&s, large, "Shape"));
    let (icon_s, icon_l) = (layer(&s, small, "Icon"), layer(&s, large, "Icon"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": shape_s, "props": {"cornerRadius": 6, "cornerStyle": "chamfer"}}));
    let polygon = node(&s, shape_l).corners;
    assert_eq!(polygon.radii[0], 6.0, "the polygon takes the radius");
    assert_eq!(polygon.style, figcraft_doc::Corners::default().style, "but has no corner style");

    ex(&mut s, "node.set", json!({"id": icon_s, "props": {"cornerRadius": 5}}));
    let figcraft_doc::NodeKind::Vector { network } = &node(&s, icon_l).kind else { panic!("not a vector") };
    assert!(network.vertices.iter().all(|p| p.radius == 5.0), "the radius rounds the other vector's points");
    healthy(&s);
}

#[test]
fn bindings_go_over_one_by_one() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "Wide", "type": "number", "value": 120}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": "ink"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "width", "variable": "Wide"}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    // The edited layer's last binding goes: the counterpart's other bindings stay.
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": null}));
    assert!(node(&s, bg_s).bound.is_empty());
    assert!(node(&s, bg_l).bound.contains_key("width"), "{:?}", node(&s, bg_l).bound);
    // Its first binding again: added to the counterpart's, not in place of them.
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "height", "variable": "Wide"}));
    let bound = node(&s, bg_l).bound;
    assert!(bound.contains_key("width") && bound.contains_key("height"), "{bound:?}");
}

#[test]
fn typing_leaves_a_fixed_width_counterpart_its_width() {
    // The source's width comes from measuring its text.
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": label_l, "props": {"textAutoResize": "height", "width": 100}}));
    let width = node(&s, label_l).width;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "A much longer label").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "A much longer label");
    assert!(node(&s, label_s).width > width, "the auto-width source grew: {} {width}", node(&s, label_s).width);
    assert_eq!(node(&s, label_l).width, width, "the fixed-width counterpart kept its width");
}

#[test]
fn auto_layout_goes_only_to_counterparts_that_can_have_it() {
    let mut s = Session::new();
    let [small, large] = set_of(&mut s, |s, v, k| {
        let props = json!({"name": "Box"});
        if k == 0 {
            ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": v, "name": "Box"}));
        } else {
            ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50, "parent": v, "props": props}));
        }
    });
    let (box_s, box_l) = (layer(&s, small, "Box"), layer(&s, large, "Box"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": box_s, "props": {"layout": "horizontal", "fill": "#ff0000"}}));
    assert!(node(&s, box_l).layout.is_none(), "a rectangle has no auto layout");
    assert_eq!(fill(&s, box_l), "FF0000", "it takes what it has");
}

#[test]
fn a_resized_vector_counterpart_scales_its_path() {
    let mut s = Session::new();
    let [small, large] = set_of(&mut s, |s, v, k| {
        let x = 10.0 + 20.0 * k as f64;
        ex(s, "vector.create", json!({"points": [[x, 10.0], [x + 40.0, 10.0], [x + 20.0, 50.0]], "closed": true, "parent": v, "name": "Icon"}));
    });
    let (icon_s, icon_l) = (layer(&s, small, "Icon"), layer(&s, large, "Icon"));
    let path_width = |s: &Session, id| match &node(s, id).kind {
        figcraft_doc::NodeKind::Vector { network } => network.bounds().unwrap().width(),
        _ => panic!("not a vector"),
    };
    let before = (node(&s, icon_l).width, path_width(&s, icon_l));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": icon_s, "props": {"width": before.0 * 2.0}}));
    assert_eq!(node(&s, icon_l).width, before.0 * 2.0);
    assert!((path_width(&s, icon_l) - before.1 * 2.0).abs() < 1e-6, "the path scaled with its box");
}

#[test]
fn a_counterpart_inside_an_instance_takes_the_fill_but_not_the_move() {
    let mut s = Session::new();
    let [small, large] = icon_set(&mut s);
    let glyph_s = layer(&s, layer(&s, small, "Badge"), "Glyph");
    let glyph_l = layer(&s, layer(&s, large, "Badge"), "Glyph");
    let at = node(&s, glyph_l).transform;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    s.begin_interaction("Move").unwrap();
    s.preview(|d, _| {
        let n = d.node_mut(glyph_s).unwrap();
        n.transform = figcraft_geom::Affine::translate((3.0, 0.0)) * n.transform;
        n.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("#ff0000").unwrap())];
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    assert_eq!(node(&s, glyph_l).transform, at, "a layer in an instance takes its place from its main");
    assert_eq!(fill(&s, glyph_l), "FF0000", "its fill is an override it takes");
    healthy(&s);
}

#[test]
fn text_typed_on_the_canvas_reaches_the_other_variants_in_one_step() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let steps = s.ds().unwrap().history.undo.len();
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "Buy").unwrap();
    assert_eq!(text(&s, label_l).characters, "L", "the other variant follows when the edit ends");
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "Buy");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!((text(&s, label_s).characters, text(&s, label_l).characters), ("S".to_string(), "L".to_string()));
}

/// A text style "Title" made from a text layer outside the set, with paragraph spacing.
fn title_style(s: &mut Session) -> serde_json::Value {
    let t = idv(&ex(s, "text.create", json!({"text": "Title", "x": 0, "y": 400, "props": {"fontSize": 32, "paragraphSpacing": 12}})));
    ex(s, "style.create", json!({"type": "text", "name": "Title", "from": t.0}))["id"].clone()
}

/// What of a text's styling chars could take from a text style: the base style and its link, and
/// the layer's paragraph spacing.
fn text_styling(s: &Session, id: NodeId) -> (figcraft_doc::TextStyle, f64, Option<figcraft_doc::StyleId>) {
    let t = text(s, id);
    (t.style, t.paragraph_spacing, node(s, id).styles.text)
}

#[test]
fn a_font_size_on_every_selected_character_stays_in_its_variant() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let own = text_styling(&s, label_l);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    // The typography panel styles the selected chars by their range.
    ex(&mut s, "text.style", json!({"id": label_s, "start": 0, "end": 1, "fontSize": 40}));
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_s).style.font_size, 40.0, "the edited text took the size");
    assert_eq!(text_styling(&s, label_l), own, "the other Label's styling stays its own");
}

/// The two Labels as "Big deal", the other Label's "Big" larger (40) than the rest of it.
fn big_deal(s: &mut Session) -> (NodeId, NodeId) {
    let [small, large, _] = set(s);
    let (label_s, label_l) = (layer(s, small, "Label"), layer(s, large, "Label"));
    ex(s, "node.set", json!({"ids": [label_s, label_l], "props": {"characters": "Big deal"}}));
    ex(s, "text.style", json!({"id": label_l, "start": 0, "end": 3, "fontSize": 40}));
    (label_s, label_l)
}

/// The font size of each char of a text.
fn sizes(s: &Session, id: NodeId) -> Vec<f64> {
    let t = text(s, id);
    (0..t.char_count()).map(|i| t.style_at(i).font_size).collect()
}

#[test]
fn typing_into_a_word_keeps_the_counterparts_own_formatting() {
    let mut s = Session::new();
    let (label_s, label_l) = big_deal(&mut s);
    let rest = sizes(&s, label_l)[4];
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, Some(2), false).unwrap();
    crate::canvas::textedit::insert(&mut s, "o").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "Biog deal", "the other Label took the typing");
    let got = sizes(&s, label_l);
    assert!(got[..4].iter().all(|z| *z == 40.0) && got[4..].iter().all(|z| *z == rest), "and kept its own sizes: {got:?}");
}

#[test]
fn typing_at_both_ends_keeps_the_counterparts_formatting_between() {
    let mut s = Session::new();
    let (label_s, label_l) = big_deal(&mut s);
    let rest = sizes(&s, label_l)[4];
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, Some(0), false).unwrap();
    crate::canvas::textedit::insert(&mut s, "A").unwrap();
    crate::canvas::textedit::set_caret(&mut s, 9, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "!").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "ABig deal!", "the other Label took both");
    let got = sizes(&s, label_l);
    assert!(got[1..4].iter().all(|z| *z == 40.0) && got[4..9].iter().all(|z| *z == rest), "and kept its own sizes between: {got:?}");
}

#[test]
fn deleting_a_word_leaves_the_counterparts_font_size_variable() {
    let mut s = Session::new();
    let (label_s, label_l) = big_deal(&mut s);
    // The other Label's "Big" stays a range of its own: underlined.
    ex(&mut s, "text.style", json!({"id": label_l, "start": 0, "end": 3, "textDecoration": "underline"}));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "body", "type": "number", "value": 16}));
    ex(&mut s, "variable.bind", json!({"ids": [label_l], "field": "fontSize", "variable": "body"}));
    assert!(node(&s, label_l).bound.contains_key("fontSize") && !text(&s, label_l).runs.is_empty());
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, Some(0), false).unwrap();
    crate::canvas::textedit::set_caret(&mut s, 4, true).unwrap();
    crate::canvas::textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "deal", "the other Label lost the word");
    assert!(node(&s, label_l).bound.contains_key("fontSize"), "but kept its variable");
    ex(&mut s, "variable.set", json!({"variable": "body", "value": 20}));
    assert!(sizes(&s, label_l).iter().all(|z| *z == 20.0), "which still sizes it: {:?}", sizes(&s, label_l));
}

#[test]
fn typing_through_the_text_commands_takes_the_text_but_not_the_styling() {
    let mut s = Session::new();
    let (label_s, label_l) = big_deal(&mut s);
    let own = sizes(&s, label_l);
    ex(&mut s, "text.style", json!({"id": label_s, "start": 4, "end": 8, "fontSize": 20}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "text.edit.begin", json!({"id": label_s, "caret": 6}));
    ex(&mut s, "text.edit.insert", json!({"text": "e"}));
    let got = sizes(&s, label_l);
    assert_eq!(text(&s, label_l).characters, "Big deeal", "the other Label took the typing as it went");
    assert_eq!((&got[..6], &got[7..]), (&own[..6], &own[6..]), "but none of the edited Label's sizes");
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!(sizes(&s, label_l), got, "nor when the editing ends");
}

#[test]
fn styling_chars_of_a_bound_text_leaves_the_counterparts_binding() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "body", "type": "number", "value": 16}));
    ex(&mut s, "variable.bind", json!({"ids": [label_s, label_l], "field": "fontSize", "variable": "body"}));
    let own = node(&s, label_l).bound;
    assert!(own.contains_key("fontSize"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "text.style", json!({"id": label_s, "start": 0, "end": 1, "fontSize": 40}));
    assert!(!node(&s, label_s).bound.contains_key("fontSize"), "the styled text let go of its variable");
    assert_eq!(node(&s, label_l).bound, own, "the other Label keeps it");
    // Styled while editing, then the editing ends.
    ex(&mut s, "edit.undo", json!({}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    ex(&mut s, "text.style", json!({"id": label_s, "start": 0, "end": 1, "fontSize": 40}));
    crate::canvas::textedit::insert(&mut s, "Some").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    assert!(!node(&s, label_s).bound.contains_key("fontSize"));
    assert_eq!(node(&s, label_l).bound, own, "the other Label keeps it when the editing ends too");
}

#[test]
fn typing_after_styling_a_word_takes_the_text_but_not_the_styling() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let size = text(&s, label_l).style.font_size;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::select_word(&mut s, 0).unwrap();
    ex(&mut s, "text.style", json!({"id": label_s, "start": 0, "end": 1, "fontSize": 40}));
    crate::canvas::textedit::set_caret(&mut s, 1, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "mall").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    let t = text(&s, label_l);
    assert_eq!(t.characters, "Small", "the other Label took the typing");
    assert!(t.spans().iter().all(|(_, _, st)| st.font_size == size), "but none of the word's size");
}

#[test]
fn typing_reaches_a_counterpart_a_command_reached_while_editing() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let spacing = text(&s, label_l).paragraph_spacing;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    ex(&mut s, "node.set", json!({"ids": [label_s], "props": {"paragraphSpacing": spacing + 8.0}}));
    crate::canvas::textedit::set_caret(&mut s, 1, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "mall").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    let t = text(&s, label_l);
    assert_eq!(t.paragraph_spacing, spacing + 8.0, "the other Label took the spacing");
    assert_eq!(t.characters, "Small", "and the typing");
    ex(&mut s, "edit.undo", json!({}));
    let t = text(&s, label_l);
    assert_eq!((t.characters.as_str(), t.paragraph_spacing), ("L", spacing), "one undo step takes both back");
}

#[test]
fn a_text_style_on_a_range_of_every_character_stays_in_its_variant() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let style = title_style(&mut s);
    let own = text_styling(&s, label_l);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "style.apply", json!({"ids": [label_s], "style": style, "start": 0, "end": 1}));
    assert_ne!(text(&s, label_s).paragraph_spacing, own.1, "the styled text took the style's spacing");
    assert_eq!(text_styling(&s, label_l), own, "the other Label's styling stays its own");
}

#[test]
fn a_text_style_on_every_selected_character_stays_in_its_variant_when_editing_ends() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let style = title_style(&mut s);
    let own = text_styling(&s, label_l);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::select_word(&mut s, 0).unwrap();
    ex(&mut s, "style.apply", json!({"style": style}));
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_ne!(text(&s, label_s).paragraph_spacing, own.1, "the edited text took the style's spacing");
    assert_eq!(text_styling(&s, label_l), own, "the other Label's styling stays its own");
}

#[test]
fn a_text_style_on_selected_characters_leaves_the_counterparts_style_link() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let style = title_style(&mut s);
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::insert(&mut s, " size").unwrap();
    crate::canvas::textedit::end(&mut s).unwrap();
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::select_word(&mut s, 0).unwrap();
    ex(&mut s, "style.apply", json!({"style": style}));
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(node(&s, label_s).styles.text, None, "only the selected word took the style");
    assert_eq!(node(&s, label_l).styles.text, None, "so the other Label is not linked whole");
}

#[test]
fn a_text_style_on_a_mixed_selection_reaches_only_the_texts_counterparts() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    // In "Size=L" the Bg is a text, so it could take the style the rectangle Bg could not.
    ex(&mut s, "edit.delete", json!({"ids": [bg_l]}));
    let bg_l = idv(&ex(&mut s, "text.create", json!({"text": "Bg", "x": 0, "y": 0, "parent": large, "props": {"name": "Bg"}})));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let style = title_style(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "style.apply", json!({"ids": [label_s, bg_s], "style": style}));
    assert!(node(&s, label_s).styles.text.is_some());
    assert_eq!(node(&s, label_l).styles.text, node(&s, label_s).styles.text, "the other Label is linked");
    assert_eq!(node(&s, bg_l).styles.text, None, "the other Bg is not: its Bg took no style");
}

#[test]
fn unbinding_a_library_variable_counts_each_variants_detachment() {
    let (mut s, path, id) = with_library("detach");
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "library.bindVariable", json!({"library": id, "variable": "Accent", "field": "fill", "ids": [bg_s, bg_l]}));
    let detached =
        |s: &Session| s.doc().unwrap().libraries.asset_counts.iter().filter(|c| c.key.starts_with("VariableID:")).map(|c| c.detached).sum::<u32>();
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": null}));
    assert!(node(&s, bg_l).bound.is_empty());
    assert_eq!(detached(&s), 2, "the variable counts as detached from both Bgs");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(detached(&s), 0, "undo takes the detachments back");
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_variable_named_by_a_number_counts_as_bound_in_every_variant() {
    let (mut s, path, id) = with_library("numbered");
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    ex(&mut s, "library.importVariable", json!({"library": id, "variable": "42"}));
    let inserted = |s: &Session| s.doc().unwrap().libraries.asset_counts.iter().map(|c| c.inserted).sum::<u32>();
    let detached = |s: &Session| s.doc().unwrap().libraries.asset_counts.iter().map(|c| c.detached).sum::<u32>();
    let was = inserted(&s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_s], "field": "fill", "variable": 42}));
    assert_eq!(node(&s, bg_l).bound.get("fill"), node(&s, bg_s).bound.get("fill"), "the other Bg took the variable");
    assert_eq!(inserted(&s) - was, 3, "the variable counts once per Bg, in each of the three variants");
    assert_eq!(detached(&s), 0, "binding detaches nothing");
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_style_named_by_a_number_as_a_property_replaces_the_counterparts_whole_paint() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 10, "height": 10, "props": {"fill": "#0000ff"}})));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "7", "from": r.0}));
    s.ds_mut().unwrap().doc_mut().node_mut(bg_l).unwrap().fills[0].opacity = 0.5;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"ids": [bg_s], "props": {"fillStyle": 7}}));
    let (src, twin) = (node(&s, bg_s), node(&s, bg_l));
    assert!(src.styles.fill.is_some());
    assert_eq!(twin.styles.fill, src.styles.fill, "the other Bg is linked to the style");
    assert_eq!(twin.fills, src.fills, "and shows its paint whole");
}

#[test]
fn a_style_set_as_a_property_replaces_the_counterparts_whole_paint() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 10, "height": 10, "props": {"fill": "#0000ff"}})));
    let style = ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "from": r.0}))["id"].clone();
    s.ds_mut().unwrap().doc_mut().node_mut(bg_l).unwrap().fills[0].opacity = 0.5;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"ids": [bg_s], "props": {"fillStyle": style}}));
    let (src, twin) = (node(&s, bg_s), node(&s, bg_l));
    assert!(src.styles.fill.is_some());
    assert_eq!(twin.styles.fill, src.styles.fill, "the other Bg is linked to the style");
    assert_eq!(twin.fills, src.fills, "and shows its paint whole");
    ex(&mut s, "node.set", json!({"ids": [bg_s], "props": {"fillStyle": null}}));
    assert_eq!(node(&s, bg_l).styles.fill, None, "unlinking reaches it too");
}

/// A checkpoint while typing in one variant (an edit made beside the typing, such as a selected
/// range's fill opacity) sends the text to the other variants as ending the edit does, in a step
/// of its own, and the editing goes on with the same selection.
#[test]
fn a_checkpoint_sends_the_typing_to_the_other_variants_in_a_step_of_its_own() {
    use crate::canvas::textedit;
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    textedit::begin(&mut s, label_s, Some(1), false).unwrap();
    textedit::insert(&mut s, "!").unwrap();
    let steps = s.undo_depth().0;
    assert!(textedit::checkpoint(&mut s).unwrap());
    assert_eq!(text(&s, label_l).characters, "S!", "the typing reached the other variant");
    assert_eq!(s.undo_depth().0, steps + 1, "a step of its own");
    let te = s.ds().unwrap().text_edit.clone().expect("still editing");
    assert_eq!((te.id, te.anchor, te.caret), (label_s, 2, 2));
    textedit::resume(&mut s).unwrap();
    textedit::insert(&mut s, "?").unwrap();
    textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "S!?", "what was typed after it goes over too");
    assert_eq!(s.undo_depth().0, steps + 2);
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!((text(&s, label_s).characters, text(&s, label_l).characters), ("S!".into(), "S!".into()), "one step back");
}
