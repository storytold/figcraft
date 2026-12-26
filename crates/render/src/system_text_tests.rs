//! Text that came from an app drawing with the system's own text drawing
//! ([`figcraft_doc::TextData::system_text`]) has its letters on whole pixels, in what is drawn.

use super::paint_behaviour_tests::page;
use super::*;
use figcraft_doc::{NodeKind, TextData};

/// The rows of a black `H` (of `size`) at `y` that are neither all background nor as dark as its stems.
fn soft_rows(system_text: bool, size: f64, y: f64) -> Option<usize> {
    figcraft_text::scan_system_fonts();
    let (mut d, p) = page();
    let mut t = TextData::new("H");
    t.style.font_size = size;
    t.system_text = system_text;
    let id = d.create(p, NodeKind::Text(t.into()), "T", 20.0, y, 1.0, 1.0).unwrap();
    let n = d.get_mut(id).unwrap();
    (n.width, n.height) = figcraft_text::auto_size(n)?;
    let pix = render_view(&d, p, &View { origin: (0.0, 0.0), scale: 1.0, width: 100, height: 100 }, &Options::default()).unwrap();
    let darkest = |y: u32| (0..100).map(|x| pix.pixel(x, y).unwrap().red()).min().unwrap_or(255);
    let rows: Vec<u8> = (0..100).map(darkest).collect();
    let page = rows[0].saturating_sub(4);
    let stems = *rows.iter().min()?;
    if stems > 128 {
        return None; // No font.
    }
    Some(rows.iter().filter(|r| **r < page && **r > stems.saturating_add(8)).count())
}

#[test]
fn letters_drawn_as_the_system_draws_them_stand_on_a_whole_pixel() {
    // A baseline can't be on a whole pixel at both of two places half a pixel apart.
    let rows = |system| [20.1, 20.6].map(|y| soft_rows(system, 40.0, y));
    let ([Some(a), Some(b)], [Some(c), Some(d)]) = (rows(true), rows(false)) else { return };
    assert_eq!(a, b, "the same letter wherever its box falls between pixels");
    assert!(a.max(b) <= 1, "only the top may fall within a pixel: {a} soft rows");
    assert!(c.max(d) == 2, "as designed, the baseline falls within a pixel too: {c}, {d}");
}
