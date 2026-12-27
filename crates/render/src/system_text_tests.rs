//! Text that came from an app drawing with the system's own text drawing
//! ([`figcraft_doc::TextData::system_text`]) has its letters on whole pixels, in what is drawn.

use super::paint_behaviour_tests::page;
use super::*;
use figcraft_doc::{NodeKind, TextData};

/// A black `H` of `size` at `y` on a grey page, changed by `edit`.
fn letter(size: f64, y: f64, edit: impl FnOnce(&mut figcraft_doc::Node, &mut TextData)) -> Pixmap {
    let (d, p, _) = scene(size, y, edit);
    whole(&d, p)
}

const VIEW: View = View { origin: (0.0, 0.0), scale: 1.0, width: 100, height: 100 };

fn whole(d: &Document, p: NodeId) -> Pixmap {
    render_view(d, p, &VIEW, &Options::default()).unwrap()
}

/// [`letter`]'s document, page and text.
fn scene(size: f64, y: f64, edit: impl FnOnce(&mut figcraft_doc::Node, &mut TextData)) -> (Document, NodeId, NodeId) {
    figcraft_text::scan_system_fonts();
    let (mut d, p) = page();
    let id = d.create(p, NodeKind::Text(TextData::new("H").into()), "T", 20.0, y, 1.0, 1.0).unwrap();
    let mut t = TextData::new("H");
    t.style.font_size = size;
    let n = d.get_mut(id).unwrap();
    edit(n, &mut t);
    n.kind = NodeKind::Text(t.into());
    if let Some(size) = figcraft_text::auto_size(n) {
        (n.width, n.height) = size;
    }
    (d, p, id)
}

/// The rows of a black `H` (of `size`) at `y` that are neither all background nor as dark as its
/// stems; `None` when nothing dark is drawn.
fn soft_rows(system_text: bool, size: f64, y: f64) -> Option<usize> {
    let pix = letter(size, y, |_, t| t.system_text = system_text);
    let darkest = |y: u32| (0..100).map(|x| pix.pixel(x, y).unwrap().red()).min().unwrap_or(255);
    let rows: Vec<u8> = (0..100).map(darkest).collect();
    let page = rows[0].saturating_sub(4);
    let stems = *rows.iter().min()?;
    (stems <= 128).then(|| rows.iter().filter(|r| **r < page && **r > stems.saturating_add(8)).count())
}

#[test]
fn letters_drawn_as_the_system_draws_them_stand_on_a_whole_pixel() {
    // A baseline can't be on a whole pixel at both of two places half a pixel apart.
    let rows = |system| [20.1, 20.6].map(|y| soft_rows(system, 40.0, y));
    let [Some(c), Some(d)] = rows(false) else { return }; // No font.
    let [Some(a), Some(b)] = rows(true) else { panic!("the letter isn't drawn") };
    assert_eq!(a, b, "the same letter wherever its box falls between pixels");
    assert!(a.max(b) <= 1, "only the top may fall within a pixel: {a} soft rows");
    assert!(c.max(d) == 2, "as designed, the baseline falls within a pixel too: {c}, {d}");
}

/// An inner shadow lies on the letters as they are drawn: a black one all over a white letter
/// leaves none of it white where the letter covers whole pixels.
#[test]
fn an_inner_shadow_lies_on_the_letters_as_drawn() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::{Effect, EffectKind, Shadow};
    for y in [20.1, 20.3, 20.6, 20.8] {
        let plain = letter(40.0, y, |_, t| t.system_text = true);
        let shaded = letter(40.0, y, |n, t| {
            t.system_text = true;
            n.fills = vec![Paint::solid(Color::WHITE)];
            let far = Shadow { color: Color::BLACK, offset: (100.0, 0.0), radius: 0.0, ..Shadow::default() };
            n.effects = vec![Effect { kind: EffectKind::InnerShadow(far), visible: true }];
        });
        for (i, (p, s)) in plain.pixels().iter().zip(shaded.pixels()).enumerate() {
            assert!(p.red() > 2 || s.red() < 8, "at {y}, ({}, {}): {}", i % 100, i / 100, s.red());
        }
    }
}

/// Drop shadows hide behind the letters, and spread from them, as they are drawn: letters on the
/// same pixels have the same shadow wherever their box falls between pixels.
#[test]
fn a_drop_shadow_goes_by_the_letters_as_drawn() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::{Effect, EffectKind, Shadow};
    let shaded = |y: f64, spread: f64| {
        letter(40.0, y, |n, t| {
            t.system_text = true;
            n.fills = vec![Paint::solid(Color::WHITE)];
            let s = Shadow { color: Color::BLACK, offset: (0.0, 0.0), radius: 0.0, spread, show_behind: false, ..Shadow::default() };
            n.effects = vec![Effect { kind: EffectKind::DropShadow(s), visible: true }];
        })
    };
    let plain = |y: f64| letter(40.0, y, |_, t| t.system_text = true);
    let off = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max();
    let ys: Vec<f64> = (0..10).map(|i| 20.0 + f64::from(i) / 10.0).collect();
    let mut pairs = 0;
    for w in ys.windows(2).filter(|w| off(&plain(w[0]), &plain(w[1])) == Some(0)) {
        pairs += 1;
        for spread in [0.0, 3.0] {
            assert!(off(&shaded(w[0], spread), &shaded(w[1], spread)) <= Some(1), "spread {spread} at {w:?}");
        }
    }
    assert!(pairs > 5, "{pairs}");
}

/// Text on a path is drawn as designed, even where a level path runs along its own baseline.
#[test]
fn letters_on_a_path_are_as_designed() {
    figcraft_text::scan_system_fonts();
    let mut own = TextData::new("H");
    (own.style.font_size, own.system_text) = (40.0, true);
    let level = figcraft_text::layout(&own, None, None).lines[0].baseline;
    let mut line = figcraft_geom::BezPath::new();
    line.move_to((0.0, level));
    line.line_to((60.0, level));
    let draw = |system| {
        letter(40.0, 20.3, |_, t| {
            (t.system_text, t.auto_resize) = (system, figcraft_doc::TextAutoResize::None);
            t.path = Some(Box::new(figcraft_doc::TextPath::new(&line)));
        })
    };
    let off = draw(true).data().iter().zip(draw(false).data()).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(off <= Some(2), "{off:?}");
}

/// A blurred backdrop shows through the letters as they are drawn: letters on the same pixels
/// have the same behind them wherever their box falls between pixels.
#[test]
fn a_blurred_backdrop_shows_through_the_letters_as_drawn() {
    use figcraft_color::{Color, Paint};
    use figcraft_doc::{Blur, Effect, EffectKind};
    let pane = |y: f64, blurred: bool| {
        let (mut d, p, id) = scene(40.0, y, |n, t| {
            t.system_text = true;
            if blurred {
                n.fills = vec![Paint { opacity: 0.1, ..Paint::solid(Color::WHITE) }];
                n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
            }
        });
        for x in 0..25 {
            let s = d.create(p, NodeKind::Rectangle, "Stripe", f64::from(x) * 4.0, 0.0, 2.0, 100.0).unwrap();
            d.get_mut(s).unwrap().fills = vec![Paint::solid(Color::from_hex("#ff0000").unwrap())];
        }
        d.reorder(id, 25).unwrap();
        whole(&d, p)
    };
    let off = |a: &Pixmap, b: &Pixmap| a.data().iter().zip(b.data()).map(|(a, b)| a.abs_diff(*b)).max();
    let ys: Vec<f64> = (0..10).map(|i| 20.0 + f64::from(i) / 10.0).collect();
    let mut pairs = 0;
    for w in ys.windows(2).filter(|w| off(&pane(w[0], false), &pane(w[1], false)) == Some(0)) {
        pairs += 1;
        let worst = off(&pane(w[0], true), &pane(w[1], true));
        assert!(worst <= Some(1), "at {w:?}: {worst:?}");
    }
    assert!(pairs > 5, "{pairs}");
}

/// What a text casts in an export that has it as vectors is drawn from its letters as designed.
#[test]
fn text_drawn_for_a_vector_export_has_its_letters_as_designed() {
    let (d, _, id) = scene(40.0, 20.3, |_, t| t.system_text = true);
    let n = d.node(id).unwrap();
    let mut want = Pixmap::new(100, 100).unwrap();
    let (path, rule) = node_outline(&d, n).unwrap();
    let Some(path) = draw::ts_path(&path) else { return }; // No font.
    let xf = tiny_skia::Transform::from_translate(20.0, 20.3);
    want.fill_path(&path, &tiny_skia::Paint { anti_alias: true, ..Default::default() }, rule, xf, None);
    let off = |how| {
        let got = render_alone(&d, id, &VIEW, how, false).unwrap();
        want.pixels().iter().zip(got.pixels()).map(|(a, b)| a.alpha().abs_diff(b.alpha())).max().unwrap()
    };
    assert!(off(Alone::Plain) <= 2 && off(Alone::WithEffects) > 20, "{} {}", off(Alone::Plain), off(Alone::WithEffects));
}

/// What a text counts for in an export of a page the system draws: by itself, the pixels its letters
/// are in; in a frame, its box from its first line down, wider where a letter leaves it at a side.
/// On other pages it is the box either way.
#[test]
fn a_text_counts_for_its_letters_in_an_export() {
    let bounds = |system: bool, alone: bool, edit: &dyn Fn(&mut figcraft_doc::Node)| {
        let (mut d, p, id) = scene(40.0, 20.0, |_, t| t.system_text = true);
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(p).unwrap().kind {
            *system_drawing = system;
        }
        edit(d.get_mut(id).unwrap());
        let n = d.node(id).unwrap();
        let (layout, dy) = figcraft_text::layout_node(n)?;
        let ink = figcraft_geom::Shape::bounding_box(&layout.to_path());
        // (Room to the left of the text's box, for a letter that leaves it there.)
        let frame = d.create(p, NodeKind::Group, "Group", 0.0, 0.0, 1.0, 1.0).unwrap();
        if !alone {
            d.reparent(id, frame, None).unwrap();
        }
        let of = if alone { id } else { frame };
        let n = d.node(id).unwrap();
        (ink.width() > 0.0).then(|| (export_bounds(&d, of).unwrap(), Rect::new(ink.x0, ink.y0 + dy, ink.x1, ink.y1 + dy), (n.width, n.height)))
    };
    let Some((b, ink, _)) = bounds(true, true, &|_| {}) else { return }; // No font.
    // The capital's height, not the line's.
    assert!((b.height() - ink.height()).abs() < 2.0, "{b:?} for {ink:?}");
    let (b, _, size) = bounds(false, true, &|_| {}).unwrap();
    assert_eq!((b.width(), b.height()), size, "elsewhere, the box");
    // In a frame: all of the box, and no more above where the lines start lower.
    let (b, _, size) = bounds(true, false, &|_| {}).unwrap();
    assert_eq!((b.width(), b.height()), size);
    let low = |n: &mut figcraft_doc::Node| {
        n.height += 30.0;
        if let NodeKind::Text(t) = &mut n.kind {
            (t.auto_resize, t.align_v) = (figcraft_doc::TextAutoResize::None, figcraft_doc::TextAlignV::Bottom);
        }
    };
    let (b, _, (_, h)) = bounds(true, false, &low).unwrap();
    assert_eq!(b.y1, 20.0 + h);
    assert!((b.y0 - 50.0).abs() <= 1.0, "from the first line down: {b:?}");
}

/// Turned text, and text with an emoji, which has no outline, count with their boxes in an export.
#[test]
fn text_without_plain_letters_counts_with_its_box() {
    let bounds = |system: bool, characters: &str, turn: f64| {
        let (mut d, p, id) = scene(40.0, 20.0, |_, t| (t.system_text, t.characters) = (true, characters.into()));
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(p).unwrap().kind {
            *system_drawing = system;
        }
        d.get_mut(id).unwrap().transform *= Affine::rotate(turn);
        export_bounds(&d, id).unwrap()
    };
    for (characters, turn) in [("H\u{1F600}", 0.0), ("H", 0.3)] {
        let (system, other) = (bounds(true, characters, turn), bounds(false, characters, turn));
        // Whole pixels round the same box.
        assert!(
            (system.width() - other.width()).abs() < 2.0 && (system.height() - other.height()).abs() < 2.0,
            "{characters}: {system:?}, {other:?}"
        );
    }
}
