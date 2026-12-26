//! Text that came from an app drawing with the system's own text drawing
//! ([`figcraft_doc::TextData::system_text`]) has its letters on whole pixels, in what is drawn.

use super::paint_behaviour_tests::page;
use super::*;
use figcraft_doc::{NodeKind, TextData};

/// A black `H` of `size` at `y` on a grey page, changed by `edit`.
fn letter(size: f64, y: f64, edit: impl FnOnce(&mut figcraft_doc::Node, &mut TextData)) -> Pixmap {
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
    render_view(&d, p, &View { origin: (0.0, 0.0), scale: 1.0, width: 100, height: 100 }, &Options::default()).unwrap()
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
