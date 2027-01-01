//! Paint bounds kept between renders ([`crate::kept`]): at every zoom and after every edit, those
//! read are the ones a render that starts afresh works out, and the image is the same.

use std::sync::{Arc, Once};

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, NodeId, NodeKind, Repeat, RepeatKind, TextAutoResize, TextData};
use figcraft_geom::Affine;

use crate::kept::Kept;
use crate::retained_tests::assert_same;
use crate::{Options, Retained, View, Work, draw, render_view};

/// System fonts load once, before any render here (new ones forget everything kept).
fn fonts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(figcraft_text::scan_system_fonts);
}

struct Scene {
    doc: Arc<Document>,
    page: NodeId,
    /// On the page: the section, the first card in it, and what the card holds.
    section: NodeId,
    card: NodeId,
    texts: [NodeId; 2],
    row: NodeId,
    turned: NodeId,
    ring: NodeId,
    dot: NodeId,
    mask: NodeId,
}

/// A text layer in a box far narrower than its line, so its glyphs reach past it.
fn long_text(d: &mut Document, parent: NodeId, size: f64, y: f64) -> NodeId {
    let mut t = TextData::new("A line of text that runs a long way out of its box");
    t.auto_resize = TextAutoResize::WidthAndHeight;
    t.style.font_size = size;
    let id = d.create(parent, NodeKind::Text(t.into()), "Text", 10.0, y, size, size).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    id
}

fn shape(d: &mut Document, parent: NodeId, (x, y, w, h): (f64, f64, f64, f64)) -> NodeId {
    let id = d.create(parent, NodeKind::Rectangle, "Shape", x, y, w, h).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex("3070E0").unwrap())];
    id
}

/// Two unclipped cards in a section: texts reaching out of their boxes and their card (a small one
/// and a large one, greeked at different zooms), a shadowed row, a turned and scaled group with a
/// blur, copies around a circle (in the second card shadowed, under an uneven scale), and a mask.
fn scene() -> Scene {
    fonts();
    let mut d = Document::new("kept");
    let page = d.first_page().unwrap();
    let section = d.create(page, NodeKind::Section { contents_hidden: false }, "Section", 0.0, 0.0, 900.0, 700.0).unwrap();
    let mut cards = Vec::new();
    for (x, uneven) in [(20.0, false), (460.0, true)] {
        let card = d.create(section, NodeKind::Frame, "Card", x, 30.0, 400.0, 600.0).unwrap();
        d.get_mut(card).unwrap().clip = false;
        d.get_mut(card).unwrap().fills = vec![Paint::solid(Color::from_hex("F0F0E0").unwrap())];
        let texts = [long_text(&mut d, card, 12.0, 10.0), long_text(&mut d, card, 40.0, 40.0)];
        let row = d.create(card, NodeKind::Frame, "Row", 10.0, 120.0, 200.0, 60.0).unwrap();
        d.get_mut(row).unwrap().clip = false;
        d.get_mut(row).unwrap().effects.push(Effect::drop_shadow());
        shape(&mut d, row, (180.0, 20.0, 60.0, 30.0));
        let turned = d.create(card, NodeKind::Group, "Turned", 40.0, 230.0, 80.0, 60.0).unwrap();
        d.get_mut(turned).unwrap().transform *= Affine::rotate(0.4) * Affine::scale(0.7);
        let blurred = shape(&mut d, turned, (0.0, 0.0, 80.0, 60.0));
        d.get_mut(blurred).unwrap().effects.push(Effect::layer_blur());
        long_text(&mut d, turned, 20.0, 20.0);
        let ring = d.create(card, NodeKind::Group, "Ring", 220.0, 380.0, 30.0, 30.0).unwrap();
        d.get_mut(ring).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 5, offset: 60.0 }));
        let inner = d.create(ring, NodeKind::Group, "Inner", 0.0, 0.0, 30.0, 30.0).unwrap();
        d.get_mut(inner).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 12, offset: 4.0 }));
        let dot = shape(&mut d, inner, (0.0, 0.0, 12.0, 30.0));
        if uneven {
            d.get_mut(ring).unwrap().transform *= Affine::scale_non_uniform(1.0, 0.6);
            d.get_mut(dot).unwrap().effects.push(Effect::drop_shadow());
        }
        let masked = d.create(card, NodeKind::Group, "Masked", 20.0, 520.0, 160.0, 60.0).unwrap();
        let mask = shape(&mut d, masked, (0.0, 0.0, 90.0, 60.0));
        d.get_mut(mask).unwrap().is_mask = true;
        shape(&mut d, masked, (40.0, 10.0, 120.0, 30.0));
        cards.push((card, texts, row, turned, ring, dot, mask));
    }
    let (card, texts, row, turned, ring, dot, mask) = cards.remove(0);
    Scene { doc: Arc::new(d), page, section, card, texts, row, turned, ring, dot, mask }
}

fn view(scale: f64) -> View {
    View { origin: (-60.0 / scale.min(1.0), -20.0), scale, width: 420, height: 320 }
}

fn preview() -> Options {
    Options { lod: true, ..Options::default() }
}

/// Render `v`, and compare the image, and every bound kept, with those worked out afresh. Returns
/// how many bounds were kept that hold in this view.
fn check(r: &mut Retained, doc: &Arc<Document>, page: NodeId, v: &View, what: &str) -> usize {
    let (shown, pix, work) = r.render(doc, page, v, &preview()).unwrap();
    let pix = pix.clone();
    assert_same(&pix, &render_view(doc, page, &shown, &preview()).unwrap(), &format!("{what} ({work:?})"));
    let greek = (v.scale <= crate::lod::MAX_SCALE).then_some(v.scale);
    let mut held = 0;
    for id in doc.ids().chain((1..2000).map(NodeId)) {
        let here = doc.page_of(id) == Some(page);
        let world = doc.world_transform(id);
        // As the draw code finds it: through the view.
        let to_page = Affine::scale(1.0 / v.scale) * (shown.transform() * world);
        if let Some((kept, _)) = r.kept().paint(id, to_page, greek) {
            let n = doc.node(id).filter(|_| here).unwrap_or_else(|| panic!("{what}: {id:?} isn't on the page"));
            let afresh = draw::local_paint_bounds(doc, n, to_page, 0, greek);
            assert_eq!(kept, afresh, "{what}: {} at {}", n.name, v.scale);
            held += 1;
        }
        if let Some(ink) = r.kept().ink(id) {
            let n = doc.node(id).filter(|_| here).unwrap_or_else(|| panic!("{what}: text {id:?} isn't on the page"));
            assert_eq!(ink, draw::text_ink(n), "{what}: the glyphs of {}", n.name);
        }
    }
    held
}

fn edit(doc: &Arc<Document>, f: impl FnOnce(&mut Document)) -> Arc<Document> {
    let mut d = (**doc).clone();
    f(&mut d);
    Arc::new(d)
}

/// Zooms at which neither text, the small one, both and (above [`crate::lod::MAX_SCALE`]) no text
/// at all is greeked.
const ZOOMS: [f64; 7] = [0.05, 0.12, 0.3, 0.45, 1.0, 0.2, 0.07];

/// (Over a second in a debug build: each render is compared with one that starts afresh.)
#[test]
fn bounds_kept_at_one_zoom_are_right_at_every_other() {
    let s = scene();
    // Whatever zoom comes first, and with it which texts are laid out first.
    for first in 0..ZOOMS.len() {
        let mut r = Retained::default();
        for k in 0..=ZOOMS.len() {
            let z = ZOOMS[(first + k) % ZOOMS.len()];
            assert!(check(&mut r, &s.doc, s.page, &view(z), &format!("from {first}, step {k}")) > 0);
        }
    }
}

#[test]
fn a_zoom_and_a_pan_find_the_bounds_of_the_render_before() {
    let mut s = scene();
    // Texts that stay in their boxes: whether they are greeked makes no difference.
    s.doc = edit(&s.doc, |d| {
        for id in d.ids().collect::<Vec<_>>() {
            if let Some(n) = d.node_mut(id).filter(|n| matches!(n.kind, NodeKind::Text(_))) {
                (n.width, n.height) = (3000.0, 200.0);
            }
        }
    });
    let mut r = Retained::default();
    let all = check(&mut r, &s.doc, s.page, &view(1.0), "first");
    for z in [0.5, 0.25, 0.125, 0.0625, 2.0] {
        let card = s.doc.node(s.card).unwrap();
        let to_page = s.doc.world_transform(s.card);
        assert!(r.kept().paint(card.id, to_page, Some(z)).is_some(), "kept for {z} before it is drawn");
        assert!(check(&mut r, &s.doc, s.page, &view(z), "zoomed") >= all, "at {z}");
    }
}

/// Copies turned around a circle share the bounds their layers have in the group itself, which a
/// render that starts afresh finds as it measures the ring. Going on from another render, the
/// first copy drawn can be a turned one: its shadows reach otherwise in the layer, and small
/// layers would be drawn exactly or as stand-ins depending on what was shown before.
#[test]
fn turned_copies_look_the_same_whatever_was_rendered_before() {
    let mut d = Document::new("ring");
    let page = d.first_page().unwrap();
    let ring = d.create(page, NodeKind::Group, "Ring", 0.0, 0.0, 200.0, 200.0).unwrap();
    d.get_mut(ring).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 1500.0 }));
    let inner = d.create(ring, NodeKind::Group, "Inner", 0.0, 0.0, 200.0, 200.0).unwrap();
    for k in 0..36 {
        let g = d.create(inner, NodeKind::Group, "Small", f64::from(k % 6) * 33.0, f64::from(k / 6) * 33.0, 12.0, 12.0).unwrap();
        d.get_mut(g).unwrap().effects.push(Effect::drop_shadow());
        shape(&mut d, g, (0.0, 0.0, 12.0, 12.0));
    }
    let doc = Arc::new(d);
    // The first copy, at the top of the ring, is out of the view.
    let at = |z: f64| View { origin: (100.0 - 450.0 / z, 400.0), scale: z, width: 900, height: 300 };
    for z in (0..20).map(|k| 0.03 + f64::from(k) * 0.002) {
        let mut r = Retained::default();
        r.render(&doc, page, &at(0.25), &preview()).unwrap();
        let (shown, pix, _) = r.render(&doc, page, &at(z), &preview()).unwrap();
        // Not a pixel off (`assert_same` lets a few be).
        assert!(pix.data() == render_view(&doc, page, &shown, &preview()).unwrap().data(), "at {z}");
    }
}

/// Every band asks for the bounds of all the page's layers: those that take a walk or a layout are
/// worked out before the first one, and nothing is laid out that no band would.
#[test]
fn bands_find_the_bounds_of_the_pages_layers_worked_out() {
    let s = scene();
    let mut texts = [NodeId(0); 2];
    let doc = edit(&s.doc, |d| texts = [12.0, 40.0].map(|size| long_text(d, s.page, size, 800.0)));
    // Large enough to be drawn in several bands; the small text is greeked.
    let v = View { width: 1100, ..view(0.2) };
    let mut r = Retained::default();
    let Some(crate::Begun::Steps(_)) = r.begin(&doc, s.page, &v, &preview(), 64) else { panic!("a full render") };
    // (Not on a machine that draws in one band.)
    let before = crate::in_bands(&v);
    let known = |r: &Retained| (r.kept().paint(s.card, doc.world_transform(s.card), Some(0.2)).is_some(), texts.map(|t| r.kept().ink(t).is_some()));
    assert_eq!(known(&r), (before, [false, before]));
    // An edit that redraws only a part of the view doesn't look at them.
    check(&mut r, &doc, s.page, &v, "drawn");
    let after = edit(&doc, |d| d.get_mut(s.mask).unwrap().width = 50.0);
    let (_, _, work) = r.render(&after, s.page, &v, &preview()).unwrap();
    assert!(matches!(work, Work::Partial { .. }), "{work:?}");
    assert_eq!(r.text_sizes_read(), 0);
}

/// A canvas asks for the image it has again and again: on a page of very many layers, looking at
/// them all each time would be most of its work.
#[test]
fn a_render_that_draws_nothing_works_no_bounds_out() {
    let s = scene();
    // Large enough to be drawn in several bands.
    let v = View { width: 1100, ..view(1.0) };
    let mut r = Retained::default();
    let card = |r: &Retained| r.kept().paint(s.card, s.doc.world_transform(s.card), None).is_some();
    check(&mut r, &s.doc, s.page, &v, "first");
    assert!(card(&r));
    // Below the view: the image stands, and the card's bounds are forgotten until they are needed.
    let after = edit(&s.doc, |d| d.get_mut(s.mask).unwrap().width = 50.0);
    let (_, _, work) = r.render(&after, s.page, &v, &preview()).unwrap();
    assert_eq!(work, Work::Reused);
    assert!(!card(&r));
}

/// (About two seconds in a debug build: each edit is made and undone at two zooms, and each render
/// compared with one that starts afresh.)
#[test]
fn edits_forget_what_they_change() {
    let s = scene();
    type Edit = Box<dyn Fn(&mut Document)>;
    let edits: Vec<(&str, Edit)> = vec![
        ("a text deep in the card gets longer", {
            let t = s.texts[1];
            Box::new(move |d| {
                if let NodeKind::Text(t) = &mut d.get_mut(t).unwrap().kind {
                    t.characters.push_str(" and then a good deal further still");
                }
            })
        }),
        ("a text grows past where it is greeked", {
            let t = s.texts[0];
            Box::new(move |d| {
                if let NodeKind::Text(t) = &mut d.get_mut(t).unwrap().kind {
                    t.style.font_size = 80.0;
                }
            })
        }),
        ("a layer moves out", {
            let t = s.dot;
            Box::new(move |d| d.get_mut(t).unwrap().transform = Affine::translate((-300.0, 80.0)))
        }),
        ("a layer is hidden", {
            let t = s.texts[1];
            Box::new(move |d| d.get_mut(t).unwrap().visible = false)
        }),
        ("a card is scaled and turned, and with it the effects inside", {
            let t = s.card;
            Box::new(move |d| d.get_mut(t).unwrap().transform *= Affine::rotate(0.3) * Affine::scale(0.4))
        }),
        ("a card clips", {
            let t = s.card;
            Box::new(move |d| d.get_mut(t).unwrap().clip = true)
        }),
        ("a shadow goes", {
            let t = s.row;
            Box::new(move |d| d.get_mut(t).unwrap().effects.clear())
        }),
        ("a mask goes", {
            let t = s.mask;
            Box::new(move |d| d.get_mut(t).unwrap().is_mask = false)
        }),
        ("the repeats inside show no more", {
            // 1,000 times 12 copies: over the cap, so the inner group shows no more than its own.
            let (t, u) = (s.ring, s.card);
            Box::new(move |d| {
                d.get_mut(t).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 1000, offset: 60.0 }));
                d.get_mut(u).unwrap().opacity = 0.9;
            })
        }),
        ("a layer goes into another", {
            let (t, u) = (s.turned, s.row);
            Box::new(move |d| d.reparent(t, u, None).unwrap())
        }),
        ("a card is deleted", {
            let t = s.card;
            Box::new(move |d| d.remove(t).map(|_| ()).unwrap())
        }),
        ("the section hides what it holds", {
            let t = s.section;
            Box::new(move |d| d.get_mut(t).unwrap().kind = NodeKind::Section { contents_hidden: true })
        }),
    ];
    let mut r = Retained::default();
    let mut doc = s.doc.clone();
    for (what, f) in &edits {
        for z in [0.3, 1.0] {
            // From what a render of the document before found, then back (undo) and on again.
            let after = edit(&doc, f);
            check(&mut r, &doc, s.page, &view(z), "before");
            check(&mut r, &after, s.page, &view(z), what);
            check(&mut r, &doc, s.page, &view(z), "undone");
            check(&mut r, &after, s.page, &view(0.12), what);
        }
        if !what.contains("deleted") {
            doc = edit(&doc, f);
        }
    }
}

#[test]
fn another_page_and_other_fonts_start_over() {
    let s = scene();
    let mut other = None;
    let doc = edit(&s.doc, |d| {
        let p = d.add_page("Other");
        let f = d.create(p, NodeKind::Group, "Group", 0.0, 0.0, 50.0, 50.0).unwrap();
        shape(d, f, (0.0, 0.0, 50.0, 50.0));
        other = Some(p);
    });
    let mut r = Retained::default();
    check(&mut r, &doc, s.page, &view(1.0), "a page");
    // `check` finds nothing kept that isn't on the page shown.
    assert!(check(&mut r, &doc, other.unwrap(), &view(1.0), "another page") > 0);
    check(&mut r, &doc, s.page, &view(0.3), "the first page again");

    let mut kept = Arc::<Kept>::default();
    Kept::follow(&mut kept, &doc, s.page, 1);
    render_with(&kept, &doc, s.page);
    Kept::follow(&mut kept, &doc, s.page, 1);
    assert!(kept.ink(s.texts[0]).is_some());
    Kept::follow(&mut kept, &doc, s.page, 2);
    assert!(kept.ink(s.texts[0]).is_none() && kept.paint(s.card, doc.world_transform(s.card), None).is_none());
}

fn render_with(kept: &Kept, doc: &Document, page: NodeId) {
    assert!(crate::render_view_with(doc, page, &view(1.0), &preview(), 0.0, Some(kept)).is_some());
}

/// A render in steps shares what is kept; dropped half-way, as each step of a zoom drops the one
/// before in the browser, it leaves what its bands found.
#[test]
fn steps_dropped_half_way_leave_what_they_found() {
    let s = scene();
    let mut r = Retained::default();
    let Some(crate::Begun::Steps(mut steps)) = r.begin(&s.doc, s.page, &view(1.0), &preview(), 64) else { panic!("a full render") };
    while !steps.step() {}
    drop(steps);
    check(&mut r, &s.doc, s.page, &view(0.6), "after");
    let Some(crate::Begun::Steps(mut steps)) = r.begin(&s.doc, s.page, &view(1.0), &preview(), 64) else { panic!("a full render") };
    assert!(r.kept().ink(s.texts[0]).is_some());
    // One still under way when the document changes keeps to its own.
    let after = edit(&s.doc, |d| d.get_mut(s.row).unwrap().transform = Affine::translate((200.0, 300.0)));
    check(&mut r, &after, s.page, &view(1.0), "edited meanwhile");
    while !steps.step() {}
    let (shown, pix) = r.finish(*steps);
    let pix = pix.clone();
    assert_same(&pix, &render_view(&s.doc, s.page, &shown, &preview()).unwrap(), "drawn for the document before");
    check(&mut r, &after, s.page, &view(1.0), "the edited one again");
}
