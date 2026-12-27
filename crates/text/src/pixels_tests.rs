//! Where [`Glyph::pixel_path`] puts letters on the pixels they are drawn on. The numbers come from
//! the face in use (skipped on a machine without fonts).

use super::*;
use figcraft_geom::Affine;
use figcraft_geom::kurbo::{PathEl, Shape};

fn glyph(c: char, size: f64) -> Option<Glyph> {
    scan_system_fonts();
    let f = db().write().unwrap().default_face()?;
    let mut t = figcraft_doc::TextData::new(c.to_string());
    (t.style.font_family, t.style.font_style) = (f.family.clone(), f.style.clone());
    t.style.font_size = size;
    layout(&t, None, None).glyphs.into_iter().next()
}

/// The box of `g`'s letter as drawn at `xf`, in device pixels, and as designed.
fn boxes(g: &Glyph, xf: Affine) -> (figcraft_geom::Rect, figcraft_geom::Rect) {
    let b = |p: figcraft_geom::BezPath| (xf * p).bounding_box();
    (b(g.pixel_path(xf).expect("upright text")), b(g.path()))
}

#[test]
fn letters_start_on_a_step_and_stand_on_a_whole_pixel() {
    // The size in pixels and the places a letter can start at within one.
    for (size, scale, steps) in [(8.0, 1.0, 5.0), (9.0, 1.0, 4.0), (12.0, 1.0, 3.0), (20.0, 1.0, 2.0), (12.0, 3.0, 1.0), (60.0, 1.0, 1.0)] {
        let Some(g) = glyph('H', size) else { return };
        for (dx, dy) in [(0.0, 0.0), (0.27, 0.4), (0.61, 0.5), (0.98, 0.77)] {
            let xf = Affine::translate((dx, dy)) * Affine::scale(scale);
            let (drawn, designed) = boxes(&g, xf);
            let start = xf * figcraft_geom::Point::new(g.x, g.y);
            // The step at or before the designed start, and the whole pixel at or below the baseline.
            let moved = (((start.x + 1e-3) * steps).floor() / steps - start.x, (start.y - 1e-3).ceil() - start.y);
            assert!((drawn.x0 - designed.x0 - moved.0).abs() < 1e-6, "{size} at {dx}: {} from {}", drawn.x0, designed.x0);
            assert!((drawn.y1 - designed.y1 - moved.1).abs() < 1e-6, "{size} at {dy}: {} from {}", drawn.y1, designed.y1);
        }
    }
}

/// One a thousandth of a pixel short of a step starts on it; one further short, on the step before.
#[test]
fn letters_a_hair_short_of_a_step_take_it() {
    let Some(g) = glyph('H', 20.0) else { return };
    let start = |x: f64| {
        let (drawn, designed) = boxes(&g, Affine::translate((x - g.x, 0.0)));
        x + drawn.x0 - designed.x0
    };
    assert!((start(4.4991) - 4.5).abs() < 1e-6, "{}", start(4.4991));
    assert!((start(4.4988) - 4.0).abs() < 1e-6, "{}", start(4.4988));
}

/// Only a font that names a glyph `o` has its letters' heights fitted. Webfonts often leave the
/// names out: then the `post` table is of version 3.
#[test]
fn letters_of_a_font_without_glyph_names_keep_their_heights() {
    use skrifa::raw::TableProvider;
    let Some(g) = glyph('o', 14.0) else { return };
    let mut bytes = g.face.bytes.data().to_vec();
    let font = skrifa::FontRef::from_index(&bytes, g.face.index).unwrap();
    if font.glyf().is_err() || !g.face.names_small_o() {
        return;
    }
    let post = font.data_for_tag(skrifa::Tag::new(b"post")).unwrap().as_bytes().as_ptr() as usize - bytes.as_ptr() as usize;
    bytes[post..post + 4].copy_from_slice(&0x0003_0000_u32.to_be_bytes());
    let bare = Face::from_bytes(crate::fontdb::FontBytes::Shared(std::sync::Arc::new(bytes)), g.face.index, None, None).unwrap();
    assert!(!bare.names_small_o());
    let g = Glyph { face: std::sync::Arc::new(bare), ..g };
    let (drawn, designed) = boxes(&g, Affine::IDENTITY);
    assert!((drawn.height() - designed.height()).abs() < 0.05, "{drawn:?} from {designed:?}");
}

/// Capitals are a whole number of pixels tall at a small whole size, where the small letters allow
/// it, and as designed at sizes between and above.
#[test]
fn small_letters_are_whole_pixels_tall() {
    let tall = |c: char, size: f64| {
        let (drawn, designed) = boxes(&glyph(c, size)?, Affine::IDENTITY);
        Some((drawn.height(), designed.height()))
    };
    let whole = |v: f64| (v - v.round()).abs() < 1e-6;
    // Only a font that names its `o` has them fitted.
    if !glyph('X', 14.0).is_some_and(|g| g.face.names_small_o()) {
        return;
    }
    let mut fitted = 0;
    for size in 8..=18 {
        // The top of `o` alone is what is fitted; `x` is flat but may be shorter.
        let Some((drawn, designed)) = tall('X', f64::from(size)) else { return };
        assert!((drawn - designed).abs() < 1.0, "{size}: {drawn} from {designed}");
        fitted += u32::from(whole(drawn) && !whole(designed));
    }
    assert!(fitted >= 3, "{fitted} sizes with whole capitals");
    for size in [13.4, 24.0, 40.0] {
        let (drawn, designed) = tall('X', size).expect("a face");
        assert!((drawn - designed).abs() < 1e-6, "{size}: {drawn} from {designed}");
    }
}

/// The heights the system draws Arial's small letters and capitals at, measured off its pixels
/// (`None`: as designed).
#[test]
fn heights_are_drawn_as_measured() {
    let measured = [
        (8, 4, None),
        (9, 5, None),
        (10, 5, Some(7)),
        (11, 6, Some(8)),
        (12, 7, Some(9)),
        (13, 7, None),
        (14, 8, None),
        (15, 8, Some(11)),
        (16, 9, Some(12)),
        (17, 9, Some(12)),
        (18, 10, Some(13)),
    ];
    for (size, small, capital) in measured {
        let px = f64::from(size);
        let designed = (0.530_27 * px, 0.715_82 * px);
        let want = (f64::from(small), capital.map_or(designed.1, f64::from));
        assert_eq!(crate::pixels::whole_heights(designed.0, designed.1, px), want, "{size} px");
    }
}

/// Small letters stay below the capitals, however close a face has the two.
#[test]
fn small_letters_never_pass_the_capitals() {
    for px in 6..=18 {
        let px = f64::from(px);
        for (small, apart) in (20..80).flat_map(|s| (1..40).map(move |a| (f64::from(s) / 100.0 * px, f64::from(a) / 100.0 * px))) {
            let capital = small + apart;
            if small > 1.0 && apart > 0.5 {
                let (s, c) = crate::pixels::whole_heights(small, capital, px);
                assert!(s <= c, "{small} and {capital} at {px} px: {s} and {c}");
            }
        }
    }
}

#[test]
fn curves_are_drawn_as_chords() {
    let Some(g) = glyph('O', 40.0) else { return };
    let quads = |p: &figcraft_geom::BezPath| p.elements().iter().filter(|e| matches!(e, PathEl::QuadTo(..))).count();
    if quads(&g.path()) == 0 {
        return; // PostScript outlines have none.
    }
    let p = g.pixel_path(Affine::IDENTITY).expect("upright text");
    assert_eq!(quads(&p), 0);
    // The chords lie inside the round letter, by less than a quarter of a pixel each side.
    let lost = g.path().area().abs() - p.area().abs();
    let round = g.path().bounding_box();
    assert!(p.bounding_box().width() <= round.width() + 1e-6 && lost.abs() < 0.25 * 4.0 * round.height(), "{lost}");
}

#[test]
fn turned_and_stretched_letters_are_drawn_as_designed() {
    let Some(g) = glyph('H', 12.0) else { return };
    for xf in [Affine::rotate(0.1), Affine::scale_non_uniform(2.0, 1.0), Affine::FLIP_X] {
        assert!(g.pixel_path(xf).is_none(), "{xf:?}");
    }
}

/// Small letters and capitals nearly as tall as each other are each drawn at the height they are given,
/// and nothing between them jumps.
#[test]
fn heights_close_to_each_other_are_both_kept() {
    let h = crate::pixels::Heights { kept: 0.7, small: 9.8, capital: 10.4, drawn_small: 10.0, drawn_capital: 11.0, top: 12.0 };
    assert!((h.fitted(9.8) - 10.0).abs() < 1e-9 && (h.fitted(10.4) - 11.0).abs() < 1e-9);
    let at: Vec<f64> = (0..130).map(|i| h.fitted(f64::from(i) / 10.0)).collect();
    assert!(at.windows(2).all(|w| w[1] - w[0] > 0.0 && w[1] - w[0] < 0.4), "{at:?}");
}

/// What is higher in a letter stays higher, also in a font whose tallest glyph hardly passes its capitals
/// or the height those are drawn at.
#[test]
fn heights_keep_their_order() {
    for top in [6.7, 6.8, 7.0, 7.05, 9.0] {
        let h = crate::pixels::Heights { kept: 0.1, small: 5.0, capital: 6.7, drawn_small: 5.0, drawn_capital: 7.0, top };
        let drawn: Vec<f64> = (0..1200).map(|i| h.fitted(f64::from(i) / 100.0)).collect();
        assert!(drawn.windows(2).all(|w| w[1] >= w[0]), "a top of {top}");
        assert!((h.fitted(6.7) - 7.0).abs() < 1e-9, "a top of {top}: {}", h.fitted(6.7));
    }
}
