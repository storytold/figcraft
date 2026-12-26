//! `text.fit`: the largest size that fits the box and a line limit, orphans avoided, and
//! data.fill sizing each copy's text.

use crate::Session;
use crate::components::tests::{ex, idv};
use figcraft_doc::{NodeId, NodeKind};
use serde_json::json;

/// A fixed-width (auto-height) headline of `width` px at 64px. Returns its id.
fn headline(s: &mut Session, text: &str, width: f64) -> NodeId {
    figcraft_text::scan_system_fonts();
    let t = idv(&ex(s, "text.create", json!({"text": text, "x": 0, "y": 0, "props": {"name": "Headline", "fontSize": 64}})));
    ex(s, "node.set", json!({"id": t, "props": {"width": width, "textAutoResize": "height"}}));
    t
}

fn size(s: &Session, id: NodeId) -> f64 {
    match &s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => t.style.font_size,
        _ => 0.0,
    }
}

#[test]
fn text_shrinks_to_its_line_limit_and_no_further() {
    let mut s = Session::new();
    let t = headline(&mut s, "Seu site e seu WhatsApp com IA, prontos em 7 dias", 600.0);
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "maxLines": 2}));
    let f = &r["fitted"][0];
    assert_eq!(f["lines"], 2, "{r}");
    assert!(f["fits"].as_bool().unwrap());
    let fitted = size(&s, t);
    assert!((64.0 * 0.6..64.0).contains(&fitted), "{fitted}");
    // The largest that fits: a pixel more breaks the limit.
    ex(&mut s, "node.set", json!({"id": t, "props": {"fontSize": fitted + 1.0}}));
    let again = ex(&mut s, "text.fit", json!({"ids": [t], "maxLines": 2}));
    assert!((again["fitted"][0]["fontSize"].as_f64().unwrap() - fitted).abs() <= 0.2, "{again}");
    // Text that already fits keeps its size; one undo restores the original.
    let short = headline(&mut s, "7 dias", 600.0);
    ex(&mut s, "text.fit", json!({"ids": [short], "maxLines": 1}));
    assert_eq!(size(&s, short), 64.0);
    // A floor that can't fit reports it instead of going below (fit never grows text).
    ex(&mut s, "node.set", json!({"id": t, "props": {"fontSize": 64}}));
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "maxLines": 1, "minSize": 50}));
    assert_eq!(r["fitted"][0]["fits"], false);
    assert_eq!(size(&s, t), 50.0);
    // Text that grows to its content has no box to fit.
    let auto = idv(&ex(&mut s, "text.create", json!({"text": "x", "x": 0, "y": 0})));
    assert!(s.execute("text.fit", &json!({"ids": [auto]})).is_err());
}

#[test]
fn a_one_word_last_line_is_avoided() {
    let mut s = Session::new();
    // At 64px in 520px this breaks with "1s." alone on the last line.
    let t = headline(&mut s, "Lighthouse 100, abre em menos de 1s.", 520.0);
    let r = ex(&mut s, "text.fit", json!({"ids": [t]}));
    assert_eq!(r["fitted"][0]["orphan"], false, "{r}");
    let doc = s.doc().unwrap();
    let NodeKind::Text(tx) = &doc.node(t).unwrap().kind else { panic!() };
    let l = figcraft_text::layout(tx, Some(520.0), None);
    let last = l.lines.last().unwrap();
    let words = tx.characters.chars().skip(last.char_start).take(last.char_end - last.char_start).collect::<String>();
    assert!(l.lines.len() == 1 || words.split_whitespace().count() > 1 || words.contains('\u{a0}'), "{words:?}");
}

/// Asserts `data.fill` keeps a short copy's font size, shrinks a long copy, and leaves the
/// source text layer untouched.
#[test]
fn data_fill_sizes_each_copys_text() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 1080, "height": 1350, "name": "Post"})));
    let t = idv(&ex(&mut s, "text.create", json!({"text": "Curto", "x": 80, "y": 80, "parent": f, "props": {"name": "Headline", "fontSize": 96}})));
    ex(&mut s, "node.set", json!({"id": t, "props": {"width": 920, "textAutoResize": "height"}}));
    let r = ex(
        &mut s,
        "data.fill",
        json!({"id": f, "rows": [
            {"Headline": {"text": "Curto", "fit": {"maxLines": 2}}},
            {"Headline": {"text": "Landing page e atendente de WhatsApp com IA, prontos em sete dias úteis", "fit": {"maxLines": 2}}}
        ]}),
    );
    let ids: Vec<NodeId> = r["ids"].as_array().unwrap().iter().map(|v| NodeId(v.as_u64().unwrap())).collect();
    let head = |s: &Session, frame: NodeId| s.doc().unwrap().node(frame).unwrap().children[0];
    assert_eq!(size(&s, head(&s, ids[0])), 96.0, "short copy keeps its size");
    assert!(size(&s, head(&s, ids[1])) < 96.0, "long copy shrinks");
    assert_eq!(size(&s, t), 96.0, "the source is untouched");
}

#[test]
fn review_fits_is_reported_from_the_final_text() {
    let mut s = Session::new();
    for (text, width, lines) in [
        ("Seu site e seu WhatsApp com IA, prontos em 7 dias", 600.0, 2.0),
        ("Lighthouse 100, abre em menos de 1s.", 520.0, 2.0),
        ("Curto", 300.0, 1.0),
    ] {
        let t = headline(&mut s, text, width);
        let r = ex(&mut s, "text.fit", json!({"ids": [t], "maxLines": lines}));
        let f = &r["fitted"][0];
        let doc = s.doc().unwrap();
        let NodeKind::Text(tx) = &doc.node(t).unwrap().kind else { panic!() };
        let real = figcraft_text::layout(tx, Some(width), None).lines.len();
        assert_eq!(f["lines"].as_u64().unwrap() as usize, real, "{r}");
        assert_eq!(f["fits"].as_bool().unwrap(), real as f64 <= lines, "{r}");
    }
}

#[test]
fn review_sizes_off_the_tenth_grid_keep_their_size_and_floor() {
    let mut s = Session::new();
    // Fits already: 14.25px stays 14.25px, not 14.2 or 14.3.
    let t = headline(&mut s, "Curto", 600.0);
    ex(&mut s, "node.set", json!({"id": t, "props": {"fontSize": 14.25}}));
    ex(&mut s, "text.fit", json!({"ids": [t], "maxLines": 1}));
    assert_eq!(size(&s, t), 14.25);
    // Can't fit: it stops at the floor, not a tenth below it.
    let long = headline(&mut s, "Seu site e seu WhatsApp com IA, prontos em 7 dias", 200.0);
    let r = ex(&mut s, "text.fit", json!({"ids": [long], "maxLines": 1, "minSize": 12.34}));
    assert_eq!(r["fitted"][0]["fits"], false, "{r}");
    assert!(size(&s, long) >= 12.34, "{}", size(&s, long));
}

#[test]
fn review_a_one_word_paragraph_is_not_an_orphan() {
    let mut s = Session::new();
    let t = headline(&mut s, "Two words\nOne", 600.0);
    let r = ex(&mut s, "text.fit", json!({"ids": [t]}));
    assert_eq!(r["fitted"][0]["orphan"], false, "{r}");
    assert_eq!(size(&s, t), 64.0, "nothing to fix, so nothing shrinks");
    let doc = s.doc().unwrap();
    let NodeKind::Text(tx) = &doc.node(t).unwrap().kind else { panic!() };
    assert_eq!(tx.characters, "Two words\nOne", "no no-break space in an earlier paragraph");
}

/// The one `fitted` entry of a `text.fit` result.
fn entry(r: &serde_json::Value) -> &serde_json::Value {
    assert_eq!(r["fitted"].as_array().map(Vec::len), Some(1), "{r}");
    &r["fitted"][0]
}

fn made(s: &mut Session, text: &str, props: serde_json::Value) -> NodeId {
    figcraft_text::scan_system_fonts();
    idv(&ex(s, "text.create", json!({"text": text, "name": "Title", "props": props})))
}

/// Text made without a box grows to the one the call gives it, on one line and wrapped: a little
/// larger no longer fits, and one undo takes it all back.
#[test]
fn text_grows_to_the_box_it_is_given() {
    let mut s = Session::new();
    let t = made(&mut s, "Fresh bread every morning", json!({"fontSize": 12}));
    let one = ex(&mut s, "text.fit", json!({"ids": [t], "width": 600, "maxLines": 1}));
    let one = entry(&one).clone();
    assert_eq!((one["lines"].as_u64(), one["fits"].as_bool()), (Some(1), Some(true)), "{one}");
    let width = one["width"].as_f64().unwrap();
    assert!(width <= 600.5 && width > 570.0, "it fills the width: {one}");

    let wrapped = ex(&mut s, "text.fit", json!({"ids": [t], "width": 600, "height": 400}));
    let wrapped = entry(&wrapped).clone();
    assert!(wrapped["lines"].as_u64() > Some(1) && wrapped["fits"] == true, "{wrapped}");
    let chosen = size(&s, t);
    assert!(chosen > one["fontSize"].as_f64().unwrap(), "{wrapped}");
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((n.width, n.height), (600.0, 400.0), "the box is the one asked for");
    let larger = ex(&mut s, "text.fit", json!({"ids": [t], "minSize": chosen + 0.2, "maxSize": chosen + 0.2}));
    assert_eq!(entry(&larger)["fits"], false, "a little larger doesn't fit: {larger}");

    for _ in 0..3 {
        ex(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(size(&s, t), 12.0, "each fit is one undo step");
}

#[test]
fn a_long_word_is_never_broken() {
    let mut s = Session::new();
    let word = "Donaudampfschifffahrtsgesellschaft";
    let t = made(&mut s, &format!("Die {word}"), json!({}));
    // The height alone would allow far larger text, with the word cut in two.
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "width": 400, "height": 900}));
    assert_eq!(entry(&r)["fits"], true, "{r}");
    let chosen = size(&s, t);
    let one = ex(&mut s, "text.measure", json!({"text": word, "props": {"fontSize": chosen}}));
    let width = one["width"].as_f64().unwrap();
    assert!(width <= 400.5 && width > 380.0, "the word fills the width: {one}");
    let cut = ex(&mut s, "text.measure", json!({"text": word, "props": {"fontSize": chosen * 1.2}, "width": 400}));
    assert!(cut["warnings"].to_string().contains(word), "{cut}");
}

#[test]
fn text_that_cannot_fit_gets_the_smallest_size_and_a_warning() {
    let mut s = Session::new();
    let t = made(&mut s, "Donaudampfschifffahrtsgesellschaft", json!({}));
    for (limits, reason) in
        [(json!({"width": 60, "height": 300, "minSize": 20}), "Donaudampf"), (json!({"width": 2000, "height": 10, "minSize": 20}), "tall")]
    {
        let mut p = limits;
        p["ids"] = json!([t]);
        let r = ex(&mut s, "text.fit", p);
        assert_eq!((entry(&r)["fits"].as_bool(), size(&s, t)), (Some(false), 20.0), "{r}");
        let warning = r["warnings"][0].as_str().unwrap();
        assert!(warning.contains("Title") && warning.contains(reason), "{warning}");
    }
    // Nothing would stop it from growing, and an impossible range is a mistake.
    assert!(s.execute("text.fit", &json!({"ids": [t], "width": 300})).is_err());
    assert!(s.execute("text.fit", &json!({"ids": [t], "height": 50, "minSize": 30, "maxSize": 20})).is_err());
}

/// Styles in one text keep their proportions, a pixel line height among them, and a size bound to
/// a variable lets go of it (the variable would write its value back).
#[test]
fn mixed_styles_and_bound_sizes_scale() {
    let mut s = Session::new();
    let t = made(&mut s, "Big and small", json!({"fontSize": 20, "lineHeight": 24}));
    ex(&mut s, "text.style", json!({"id": t, "start": 8, "end": 13, "fontSize": 10}));
    ex(&mut s, "variable.createCollection", json!({"name": "Type"}));
    ex(&mut s, "variable.create", json!({"collection": "Type", "name": "title", "type": "number", "value": 20}));
    let bound = made(&mut s, "Bound", json!({"fontSize": 20}));
    ex(&mut s, "variable.bind", json!({"ids": [bound], "field": "fontSize", "variable": "title"}));
    ex(&mut s, "text.fit", json!({"ids": [t, bound], "width": 600, "maxLines": 1}));
    assert!(size(&s, bound) > 25.0, "{}", size(&s, bound));
    let doc = s.doc().unwrap();
    let NodeKind::Text(tx) = &doc.node(t).unwrap().kind else { panic!() };
    let (big, small) = (tx.style_at(0), tx.style_at(9));
    assert!(big.font_size > 25.0, "{}", big.font_size);
    assert!((big.font_size / small.font_size - 2.0).abs() < 0.02, "{} {}", big.font_size, small.font_size);
    let figcraft_doc::LineHeight::Pixels(line) = big.line_height else { panic!("{:?}", big.line_height) };
    assert!((line / big.font_size - 1.2).abs() < 0.01, "{line}");
}

#[test]
fn several_texts_share_the_largest_size_all_fit_at() {
    let mut s = Session::new();
    let short = made(&mut s, "Rye", json!({"fontSize": 14}));
    let long = made(&mut s, "Sourdough with walnuts", json!({"fontSize": 30}));
    let limits = json!({"ids": [short, long], "width": 300, "height": 60, "maxLines": 1});
    let r = ex(&mut s, "text.fit", limits.clone());
    let alone: Vec<f64> = r["fitted"].as_array().unwrap().iter().map(|f| f["fontSize"].as_f64().unwrap()).collect();
    assert!(alone[0] > alone[1], "each has its own size: {r}");
    let mut same = limits;
    same["same"] = json!(true);
    let r = ex(&mut s, "text.fit", same);
    assert!(r["fitted"].as_array().unwrap().iter().all(|f| f["fits"] == true), "{r}");
    assert_eq!((size(&s, short), size(&s, long)), (alone[1], alone[1]), "the size of the one with the least room");
}

/// `fit` in a `children` tree sizes the text as it is made, in the same undo step.
#[test]
fn text_is_fitted_as_it_is_created() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = s.page().unwrap();
    let tree = |fit: serde_json::Value| {
        json!({"type": "frame", "width": 800, "height": 600, "children": [
            {"type": "text", "text": "Fresh bread every morning", "x": 40, "y": 40, "width": 720, "height": 200, "fit": fit}
        ]})
    };
    let r = ex(&mut s, "node.create", tree(json!(true)));
    let made = &r["children"][0];
    let t = idv(made);
    assert_eq!(made["fit"]["fits"], true, "{r}");
    assert_eq!(made["fit"]["fontSize"].as_f64(), Some(size(&s, t)), "{r}");
    assert!(made["fit"]["height"].as_f64() <= Some(200.5) && size(&s, t) > 40.0, "{r}");
    assert_eq!(s.doc().unwrap().node(t).unwrap().height, 200.0);
    ex(&mut s, "edit.undo", json!({}));
    assert!(s.doc().unwrap().node(page).unwrap().children.is_empty(), "one undo step");

    for (params, says) in [
        (tree(json!({"size": 3})), "`size`"),
        (json!({"type": "text", "text": "Hi", "fit": true}), "width"),
        (json!({"type": "rectangle", "fit": true}), "text"),
    ] {
        let e = s.execute("node.create", &params).unwrap_err().to_string();
        assert!(e.contains(says), "{e}");
    }
}

/// What limits a size besides the box: the sizes the other styles and texts have, and the lines the
/// layer shows.
#[test]
fn sizes_stay_within_what_every_part_allows() {
    let mut s = Session::new();
    let t = made(&mut s, "aB", json!({"fontSize": 10}));
    ex(&mut s, "text.style", json!({"id": t, "start": 1, "end": 2, "fontSize": 40}));
    ex(&mut s, "text.fit", json!({"ids": [t], "width": 90000, "height": 90000}));
    let NodeKind::Text(tx) = &s.doc().unwrap().node(t).unwrap().kind else { panic!() };
    let ratio = tx.style_at(1).font_size / tx.style_at(0).font_size;
    assert!((ratio - 4.0).abs() < 0.01, "the largest style stops the others: {ratio}");
    let past = json!({"ids": [t], "width": 90000, "height": 90000, "minSize": 2000, "maxSize": 3000});
    assert!(s.execute("text.fit", &past).is_err(), "a floor the largest style can't follow is refused");

    // Shrinking only, a blank text neither grows nor lets the others be larger than it.
    let (blank, large) = (headline(&mut s, "", 300.0), headline(&mut s, "Rye", 300.0));
    ex(&mut s, "node.set", json!({"id": blank, "props": {"fontSize": 50}}));
    ex(&mut s, "text.fit", json!({"ids": [large, blank], "same": true}));
    assert_eq!((size(&s, large), size(&s, blank)), (50.0, 50.0));
    let r = ex(&mut s, "text.fit", json!({"ids": [blank], "minSize": 60, "maxSize": 70}));
    assert_eq!((size(&s, blank), entry(&r)["fits"].as_bool()), (60.0, Some(true)), "{r}");

    // Lines the layer would cut off don't count as fitting.
    let cut = headline(&mut s, "Sourdough with walnuts", 300.0);
    ex(&mut s, "node.set", json!({"id": cut, "props": {"maxLines": 1}}));
    let r = ex(&mut s, "text.fit", json!({"ids": [cut], "minSize": 5}));
    assert_eq!((entry(&r)["lines"].as_u64(), entry(&r)["fits"].as_bool()), (Some(1), Some(true)), "{r}");

    let f = idv(&ex(&mut s, "frame.create", json!({"width": 400, "height": 400})));
    ex(&mut s, "text.create", json!({"text": "Rye", "parent": f, "width": 300, "name": "Title"}));
    let grow = json!({"id": f, "rows": [{"Title": {"text": "Rye", "fit": {"maxSize": 90}}}]});
    assert!(s.execute("data.fill", &grow).is_err(), "copies only shrink");
}

/// The size is worked out from what the layer ends up with: its variables' values, and the height
/// it was given though layers follow it in the parent.
#[test]
fn a_created_text_is_fitted_to_its_final_content_and_box() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Copy"}));
    ex(&mut s, "variable.create", json!({"collection": "Copy", "name": "title", "type": "string", "value": "A\nB\nC"}));
    let bound = json!({"characters": s.doc().unwrap().variables.get("title").unwrap().id});
    let r = ex(&mut s, "text.create", json!({"text": "A", "width": 300, "height": 90, "fit": true, "props": {"boundVariables": bound}}));
    assert_eq!(r["fit"]["lines"], 3, "{r}");
    let m = ex(&mut s, "text.measure", json!({"text": "A", "props": {"boundVariables": bound}}));
    assert_eq!(m["lines"], 3, "{m}");

    let r = ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "width": 400, "height": 200, "props": {"layout": "vertical"}, "children": [
            {"type": "text", "text": "Fresh bread", "width": 300, "height": 200, "fit": true},
            {"type": "rectangle", "width": 300, "height": 100}
        ]}),
    );
    let t = idv(&r["children"][0]);
    assert_eq!(s.doc().unwrap().node(t).unwrap().height, 200.0, "{r}");
}

#[test]
fn measuring_text_changes_nothing() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let page = s.page().unwrap();
    let r = ex(&mut s, "text.measure", json!({"text": "Fresh bread every morning", "props": {"fontSize": 40}}));
    let wide = r["width"].as_f64().unwrap();
    assert_eq!(r["lines"], 1, "{r}");
    let r = ex(&mut s, "text.measure", json!({"text": "Fresh bread every morning", "props": {"fontSize": 40}, "width": wide * 0.6}));
    assert!(r["lines"].as_u64() > Some(1) && r["width"].as_f64() < Some(wide), "{r}");
    assert!(s.doc().unwrap().node(page).unwrap().children.is_empty());
}

/// Auto layout holds a fixed-size text to its min and max sizes after the command, so that is the box
/// to fit.
#[test]
fn the_box_is_the_one_auto_layout_leaves() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let r = ex(
        &mut s,
        "node.create",
        json!({"type": "frame", "width": 400, "height": 400, "props": {"layout": "vertical"}, "children": [
            {"type": "text", "text": "Sourdough", "width": 300, "height": 200, "fit": true, "props": {"maxWidth": 100}}
        ]}),
    );
    let made = &r["children"][0];
    let t = idv(made);
    assert_eq!(s.doc().unwrap().node(t).unwrap().width, 100.0, "{r}");
    let width = made["fit"]["width"].as_f64().unwrap();
    assert!(made["fit"]["fits"] == true && width <= 100.5 && width > 90.0, "{r}");
    let created = size(&s, t);

    let r = ex(&mut s, "text.fit", json!({"ids": [t], "width": 300, "height": 200}));
    assert_eq!((entry(&r)["fits"].as_bool(), size(&s, t)), (Some(true), created), "{r}");

    // A max height holds an auto-height text too.
    ex(&mut s, "node.set", json!({"id": t, "props": {"maxHeight": 20}}));
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "width": 100, "maxLines": 1, "minSize": 4}));
    assert!(entry(&r)["fits"] == true && entry(&r)["height"].as_f64() <= Some(20.5) && size(&s, t) < created, "{r}");
}

#[test]
fn a_line_limit_still_counts_once_a_height_is_set() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let r = ex(&mut s, "text.create", json!({"text": "A\nB", "width": 300, "height": 300, "fit": true, "props": {"maxLines": 1}}));
    assert_eq!((r["fit"]["fits"].as_bool(), r["fit"]["lines"].as_u64()), (Some(false), Some(2)), "{r}");
    assert!(r["warnings"].to_string().contains("maxLines is 1"), "{r}");
    let t = headline(&mut s, "A\nB", 300.0);
    ex(&mut s, "node.set", json!({"id": t, "props": {"maxLines": 1}}));
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "height": 300}));
    assert_eq!(entry(&r)["fits"], false, "{r}");
}

/// Tall words that share a line at a larger size take less height than on two lines at a smaller one.
#[test]
fn mixed_line_heights_get_the_largest_size_that_fits() {
    let mut s = Session::new();
    let text = "aaaa aa aa";
    let t = made(&mut s, text, json!({"fontSize": 10, "lineHeight": "100%"}));
    ex(&mut s, "text.style", json!({"id": t, "start": 5, "end": 10, "lineHeight": "200%"}));
    let wide =
        |s: &mut Session, text: &str| ex(s, "text.measure", json!({"text": text, "props": {"fontSize": 100}}))["width"].as_f64().unwrap() / 100.0;
    // Up to `narrow` px the lines are "aaaa aa" and "aa", both tall; above it "aaaa" and "aa aa", with
    // one tall.
    let narrow = 200.0 / wide(&mut s, "aaaa aa");
    assert!(200.0 / wide(&mut s, "aa aa") > narrow * 1.2, "\"aa aa\" still has room there");
    let (low, high) = ((narrow * 0.9).floor(), (narrow * 1.5).ceil());
    let height = narrow * 3.3;
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "width": 200, "height": height, "minSize": low, "maxSize": high}));
    assert_eq!(entry(&r)["fits"], true, "{r}");
    let chosen = size(&s, t);
    assert!(chosen > narrow && (height - chosen * 3.0).abs() < 1.5, "{chosen} over {narrow}: {r}");
    let smaller = ex(&mut s, "text.fit", json!({"ids": [t], "minSize": low, "maxSize": low}));
    assert_eq!(entry(&smaller)["fits"], false, "the smallest size fits less: {smaller}");
}

/// A `minSize` the call names holds for every text that shares a size.
#[test]
fn a_shared_size_keeps_the_smallest_size_asked_for() {
    let mut s = Session::new();
    let (large, small) = (headline(&mut s, "Rye", 300.0), headline(&mut s, "Rye", 300.0));
    ex(&mut s, "node.set", json!({"id": large, "props": {"fontSize": 100}}));
    ex(&mut s, "node.set", json!({"id": small, "props": {"fontSize": 20}}));
    let e = s.execute("text.fit", &json!({"ids": [large, small], "same": true, "minSize": 30})).unwrap_err().to_string();
    assert!(e.contains("20 px") && e.contains("30 px"), "{e}");
    assert_eq!((size(&s, large), size(&s, small)), (100.0, 20.0));
    ex(&mut s, "text.fit", json!({"ids": [large, small], "same": true}));
    assert_eq!((size(&s, large), size(&s, small)), (20.0, 20.0));
}

/// Without leave to grow, a text smaller than `minSize` keeps its size, and the call says so.
#[test]
fn text_already_under_the_smallest_size_is_warned_about() {
    let mut s = Session::new();
    let (a, b) = (made(&mut s, "Rye", json!({"fontSize": 20})), made(&mut s, "Oat", json!({"fontSize": 20})));
    for t in [a, b] {
        ex(&mut s, "node.set", json!({"id": t, "props": {"width": 300, "textAutoResize": "height"}}));
    }
    let r = ex(&mut s, "text.fit", json!({"ids": [a, b], "same": true, "minSize": 30}));
    assert_eq!((size(&s, a), size(&s, b)), (20.0, 20.0));
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.len() == 2 && warnings.iter().all(|w| w.to_string().contains("smaller than `minSize` (30)")), "{r}");
    ex(&mut s, "node.set", json!({"id": a, "props": {"width": 5}}));
    let r = ex(&mut s, "text.fit", json!({"ids": [a], "minSize": 30}));
    assert_eq!(entry(&r)["fits"], false, "{r}");
    assert!(r["warnings"].to_string().contains("does not fit") && !r["warnings"].to_string().contains("smallest size allowed"), "{r}");
}

/// Line heights round to whole pixels, so many small lines can take less than their sizes suggest.
#[test]
fn rounded_line_heights_do_not_rule_out_a_size_that_fits() {
    let mut s = Session::new();
    let t = made(&mut s, &["a"; 20].join("\n"), json!({"fontSize": 2.5, "lineHeight": "100%"}));
    ex(&mut s, "text.style", json!({"id": t, "start": 0, "end": 1, "fontSize": 2.6}));
    let r = ex(&mut s, "text.fit", json!({"ids": [t], "width": 500, "height": 20, "minSize": 1}));
    assert!(entry(&r)["fits"] == true && size(&s, t) > 1.2, "{r}");
}

/// A smaller size without the orphan can put tall words on two lines, and no longer fit.
#[test]
fn an_orphan_is_not_avoided_at_a_size_that_does_not_fit() {
    let mut s = Session::new();
    let t = made(&mut s, "aaaa aa aa aa", json!({"fontSize": 100, "lineHeight": "100%"}));
    ex(&mut s, "text.style", json!({"id": t, "start": 5, "end": 10, "lineHeight": "300%"}));
    let r = ex(&mut s, "text.measure", json!({"text": "aaaa aa", "props": {"fontSize": 100}}));
    // Just too large for "aaaa aa" on one line: "aaaa", the tall "aa aa", then "aa" alone.
    let large = (200.0 / (r["width"].as_f64().unwrap() / 100.0) * 1.03 * 10.0).round() / 10.0;
    let fit = json!({"ids": [t], "width": 200, "height": large * 5.1, "maxSize": large, "orphans": true});
    let r = ex(&mut s, "text.fit", fit);
    assert_eq!((entry(&r)["fits"].as_bool(), entry(&r)["lines"].as_u64()), (Some(true), Some(3)), "{r}");
}

/// A text that fills its parent is fitted to the height its siblings leave at their new sizes.
#[test]
fn text_that_fills_its_parent_fits_what_its_siblings_leave() {
    figcraft_text::scan_system_fonts();
    for same in [false, true] {
        let mut s = Session::new();
        let r = ex(
            &mut s,
            "node.create",
            json!({"type": "frame", "width": 1000, "height": 400, "props": {"layout": "vertical"}, "children": [
                {"type": "text", "text": "x", "width": 900, "height": 100, "props": {"fontSize": 10, "lineHeight": "100%"}},
                {"type": "text", "text": "a\nb\nc", "width": 900, "props": {"fontSize": 10, "lineHeight": "100%"}}
            ]}),
        );
        let (fills, sibling) = (idv(&r["children"][0]), idv(&r["children"][1]));
        ex(&mut s, "node.set", json!({"id": fills, "props": {"sizingV": "fill"}}));
        let height = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().height;
        assert_eq!((height(&s, fills), height(&s, sibling)), (370.0, 30.0));

        let r = ex(&mut s, "text.fit", json!({"ids": [fills, sibling], "maxSize": 110, "same": same}));
        let entries = r["fitted"].as_array().unwrap();
        assert_eq!(entries.iter().map(idv).collect::<Vec<_>>(), [fills, sibling], "{r}");
        assert!(entries.iter().all(|e| e["fits"] == true), "{r}");
        assert!(entries[0]["height"].as_f64().unwrap() <= height(&s, fills) + 0.5, "{r}");
        if same {
            assert!(size(&s, fills) == size(&s, sibling) && (98.0..=101.0).contains(&size(&s, fills)), "{r}");
        } else {
            assert_eq!(size(&s, sibling), 110.0, "{r}");
            assert!((68.0..=71.0).contains(&size(&s, fills)), "{r}");
        }
    }
}

/// No style stops at 1 px while the others go on shrinking.
#[test]
fn the_smallest_style_keeps_its_proportion() {
    let mut s = Session::new();
    let t = made(&mut s, "aB", json!({"fontSize": 80}));
    ex(&mut s, "text.style", json!({"id": t, "start": 1, "end": 2, "fontSize": 5}));
    let limits = json!({"ids": [t], "width": 10, "height": 10});
    let r = ex(&mut s, "text.fit", limits);
    assert_eq!((entry(&r)["fits"].as_bool(), size(&s, t)), (Some(false), 16.0), "{r}");
    let NodeKind::Text(tx) = &s.doc().unwrap().node(t).unwrap().kind else { panic!() };
    assert_eq!(tx.style_at(1).font_size, 1.0);
    let e = s.execute("text.fit", &json!({"ids": [t], "width": 10, "height": 10, "maxSize": 8})).unwrap_err().to_string();
    assert!(e.contains("maxSize") && e.contains("16"), "{e}");
}

/// A justified line reaches the right edge, and the width reported says so.
#[test]
fn justified_text_is_as_wide_as_it_is_drawn() {
    figcraft_text::scan_system_fonts();
    let mut s = Session::new();
    let text = "Fresh bread every morning from the oven";
    let left = json!({"text": text, "props": {"fontSize": 30}, "width": 300});
    let r = ex(&mut s, "text.measure", left);
    assert!(r["lines"].as_u64() > Some(1) && r["width"].as_f64() < Some(299.0), "{r}");
    let justified = json!({"fontSize": 30, "textAlignHorizontal": "justified"});
    let r = ex(&mut s, "text.measure", json!({"text": text, "props": justified, "width": 300}));
    assert!((r["width"].as_f64().unwrap() - 300.0).abs() < 0.5, "{r}");
    let r = ex(&mut s, "text.create", json!({"text": text, "width": 300, "height": 500, "fit": {"maxSize": 30}, "props": justified}));
    assert!((r["fit"]["width"].as_f64().unwrap() - 300.0).abs() < 0.5, "{r}");
}
