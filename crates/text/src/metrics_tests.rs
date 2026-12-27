//! Text metric rules measured against documents re-saved by other software: line heights worked
//! out from the font are whole pixels (ones given in pixels keep their fraction), advances sit on a grid of 1024 steps per em, and letter spacing goes between glyphs
//! only. Each case derives its numbers from the face in use (skipped on a machine without fonts);
//! the last test pins sizes that were measured, for the one font build they were measured with.

use super::*;
use figcraft_doc::{LetterSpacing, LineHeight, TextAutoResize, TextData};

fn face() -> Option<std::sync::Arc<Face>> {
    scan_system_fonts();
    db().write().unwrap().default_face()
}

fn text(s: &str, f: &Face, size: f64) -> TextData {
    let mut t = TextData::new(s);
    (t.style.font_family, t.style.font_style) = (f.family.clone(), f.style.clone());
    t.style.font_size = size;
    t.auto_resize = TextAutoResize::WidthAndHeight;
    t
}

#[test]
fn line_heights_are_whole_pixels() {
    let Some(f) = face() else { return };
    let own = |size: f64| (f.ascent + f.descent + f.line_gap.max(0.0)) * size / f.upem;
    // (font size, line height, expected line height, derivation)
    let cases = [
        (11.0, LineHeight::Percent(130.0), 14.0, "14.3 rounds down"),
        (13.0, LineHeight::Percent(140.0), 18.0, "18.2 rounds down"),
        (15.0, LineHeight::Percent(150.0), 23.0, "22.5: halves round up"),
        (17.0, LineHeight::Percent(150.0), 26.0, "25.5: halves round up"),
        (22.0, LineHeight::Percent(125.0), 28.0, "27.5: halves round up"),
        (48.0, LineHeight::Percent(110.0), 53.0, "52.8 rounds up"),
        (14.0, LineHeight::Pixels(20.0), 20.0, "whole pixels stay"),
        (14.0, LineHeight::Auto, (own(14.0) + 0.5).floor(), "Auto: the font's own line height, rounded"),
        (20.0, LineHeight::Auto, (own(20.0) + 0.5).floor(), "Auto at 20 px"),
        (24.0, LineHeight::Auto, (own(24.0) + 0.5).floor(), "Auto at 24 px"),
        (32.0, LineHeight::Auto, (own(32.0) + 0.5).floor(), "Auto at 32 px"),
        (0.5, LineHeight::Percent(100.0), 0.5, "under a pixel: kept, so lines don't collapse"),
    ];
    for (size, lh, want, why) in cases {
        let mut t = text("Ag\nAg", &f, size);
        t.style.line_height = lh;
        let l = layout(&t, None, None);
        assert_eq!(l.lines.len(), 2);
        assert!((l.height - 2.0 * want).abs() < 1e-9, "{why}: two lines are {} tall, not {}", l.height, 2.0 * want);
        // The rounded height is what the glyphs centre in; the baseline itself is not rounded.
        let (asc, desc) = (f.ascent * size / f.upem, f.descent * size / f.upem);
        for (i, line) in l.lines.iter().enumerate() {
            let baseline = i as f64 * want + (want - asc - desc) / 2.0 + asc;
            assert!((line.height - want).abs() < 1e-9 && (line.baseline - baseline).abs() < 1e-9, "{why}: line {i} baseline {}", line.baseline);
        }
    }
}

/// A line height given in pixels keeps its fraction: lines 22.5 px apart stay 22.5 apart, the
/// glyphs centred in each, and the box rounds the lines' total up to a whole pixel (three lines of
/// 22.5 are 68 tall, three of 18.4 are 56), as the reference tool lays them out.
#[test]
fn pixel_line_heights_keep_their_fraction() {
    let Some(f) = face() else { return };
    for (size, px, lines, want_box) in [(17.0, 22.5, 3, 68.0), (17.0, 22.5, 4, 90.0), (16.0, 18.4, 3, 56.0), (14.0, 20.4, 2, 41.0)] {
        let mut t = text(&vec!["Ag"; lines].join("\n"), &f, size);
        t.style.line_height = LineHeight::Pixels(px);
        let l = layout(&t, None, None);
        assert_eq!(l.lines.len(), lines);
        assert_eq!(l.height, want_box, "{lines} lines of {px} px");
        let (asc, desc) = (f.ascent * size / f.upem, f.descent * size / f.upem);
        for (i, line) in l.lines.iter().enumerate() {
            let baseline = i as f64 * px + (px - asc - desc) / 2.0 + asc;
            assert!((line.height - px).abs() < 1e-9 && (line.baseline - baseline).abs() < 1e-9, "{px} px: line {i} baseline {}", line.baseline);
        }
    }
}

/// Cut to its box's height, the text keeps a whole-pixel height too (one line of 22.5 is 23).
#[test]
fn text_cut_to_its_height_keeps_a_whole_pixel_height() {
    let Some(f) = face() else { return };
    let mut t = text("Ag\nAg", &f, 17.0);
    t.style.line_height = LineHeight::Pixels(22.5);
    t.auto_resize = figcraft_doc::TextAutoResize::Truncate;
    let l = layout(&t, Some(200.0), Some(30.0));
    assert_eq!(l.lines.len(), 1);
    assert_eq!(l.height, l.height.ceil(), "one line of 22.5 px");
    assert!(l.height > 22.5);
}

#[test]
fn advances_sit_on_a_grid_of_1024_per_em() {
    let Some(f) = face() else { return };
    for size in [11.0, 13.0, 15.0, 48.0] {
        let l = layout(&text("Hamburgefonstiv AVATAR To Ty.", &f, size), None, None);
        for g in &l.glyphs {
            let steps = g.advance / size * 1024.0;
            assert!((steps - steps.round()).abs() < 1e-6, "{size} px: glyph {} advances {steps} steps", g.gid);
        }
        // One glyph, so no kerning: its own advance, rounded to the grid, times the size.
        let l = layout(&text("n", &f, size), None, None);
        let own = (f.advance(f.glyph_for('n')) * 1024.0 / f.upem).round() / 1024.0 * size;
        assert!((l.width - own).abs() < 1e-9, "{size} px: {} != {own}", l.width);
    }
}

#[test]
fn letter_spacing_goes_between_glyphs_only() {
    let Some(f) = face() else { return };
    let plain = layout(&text("abc", &f, 20.0), None, None);
    for (ls, px) in [(LetterSpacing::Pixels(5.0), 5.0), (LetterSpacing::Percent(8.0), 1.6), (LetterSpacing::Percent(-3.0), -0.6)] {
        let mut t = text("abc", &f, 20.0);
        t.style.letter_spacing = ls;
        let l = layout(&t, None, None);
        assert!((l.width - plain.width - 2.0 * px).abs() < 1e-9, "{ls:?}: two gaps, {} vs {}", l.width, plain.width);
        for (i, (g, p)) in l.glyphs.iter().zip(&plain.glyphs).enumerate() {
            assert!((g.x - p.x - i as f64 * px).abs() < 1e-9, "{ls:?}: glyph {i} at {}", g.x);
        }
        // Trailing spaces stay outside the width, and so does the spacing before them.
        t.characters = "abc  ".into();
        assert!((layout(&t, None, None).width - l.width).abs() < 1e-9, "{ls:?}: trailing spaces");
        // A box as wide as the text holds it on one line.
        t.characters = "abc".into();
        t.auto_resize = TextAutoResize::Height;
        assert_eq!(layout(&t, Some(l.width.ceil()), None).lines.len(), 1, "{ls:?}: wraps in its own width");
    }
}

/// Box sizes measured for Inter 3 (2816 units per em); skipped where that build isn't installed.
#[test]
fn measured_box_sizes() {
    scan_system_fonts();
    // (text, style, size, line height %, letter spacing %, box width, box height)
    let cases = [
        ("RIDGELINE UI  ·  VERSION 2.4", "SemiBold", 11.0, 130.0, 8.0, 178.0, 14.0),
        ("Foundations and components", "Bold", 48.0, 110.0, -3.0, 661.0, 53.0),
        ("Colour", "Bold", 22.0, 125.0, -1.0, 72.0, 28.0),
        ("Pine", "SemiBold", 15.0, 140.0, 0.0, 32.0, 21.0),
        ("6 steps", "Medium", 13.0, 140.0, 0.0, 47.0, 18.0),
        ("Slate 300", "Medium", 13.0, 140.0, 0.0, 60.0, 18.0),
        ("Three ramps: Pine for actions, Sunset for highlights, Slate for text and surfaces.", "Regular", 15.0, 150.0, 0.0, 563.0, 23.0),
    ];
    for (s, style, size, lh, ls, w, h) in cases {
        let Some(f) = find_face("Inter", style).filter(|f| f.family == "Inter" && f.style == style && f.upem == 2816.0 && !f.is_variable()) else {
            continue;
        };
        let mut t = text(s, &f, size);
        t.style.line_height = LineHeight::Percent(lh);
        t.style.letter_spacing = LetterSpacing::Percent(ls);
        let l = layout(&t, None, None);
        assert_eq!((l.width.ceil(), l.height), (w, h), "{s:?}: line width {}", l.width);
    }
}

/// A line height in pixels is the distance between baselines even when the lines differ in size
/// or font (whose ascent and descent sit differently in the em): a later line doesn't move by its
/// own metrics on top of the line height. Auto lines still sit by their own metrics.
#[test]
fn pixel_line_height_spaces_baselines_of_mixed_sizes() {
    let Some(f) = face() else { return };
    if (f.ascent - f.descent).abs() < 1e-9 {
        return;
    }
    let mut same = text("Ag", &f, 84.0);
    same.style.line_height = LineHeight::Pixels(115.0);
    let first = layout(&same, None, None).lines[0].baseline;
    let mut t = text("Ag\nAg\nAg", &f, 84.0);
    t.style.line_height = LineHeight::Pixels(115.0);
    let mut big = t.style.clone();
    big.font_size = 100.0;
    t.runs.push(figcraft_doc::StyleRun { start: 3, end: 5, style: big.clone() });
    let l = layout(&t, None, None);
    assert_eq!(l.lines.len(), 3);
    assert!((l.lines[0].baseline - first).abs() < 1e-9, "the first line keeps its place");
    for w in l.lines.windows(2) {
        assert!((w[1].baseline - w[0].baseline - 115.0).abs() < 1e-9, "baselines {} and {}", w[0].baseline, w[1].baseline);
    }
    // A line whose height differs from the line before's (Auto, a percentage or another pixel
    // height) is centred in its own line by its own ascent and descent.
    let lean = (f.ascent - f.descent) * 100.0 / f.upem / 2.0;
    for (above, own, why) in [
        (LineHeight::Auto, LineHeight::Auto, "Auto after Auto"),
        (LineHeight::Auto, LineHeight::Pixels(115.0), "pixels after Auto"),
        (LineHeight::Pixels(115.0), LineHeight::Pixels(130.0), "pixels after other pixels"),
        (LineHeight::Pixels(115.0), LineHeight::Percent(120.0), "a percentage after pixels"),
    ] {
        t.style.line_height = above;
        big.line_height = own;
        t.runs = vec![figcraft_doc::StyleRun { start: 3, end: 5, style: big.clone() }];
        let l = layout(&t, None, None);
        let line = &l.lines[1];
        assert!((line.baseline - (line.top + line.height / 2.0) - lean).abs() < 1e-9, "{why}: baseline {}", line.baseline);
    }
    // A range edit that leaves the line break at the text's height: the second line's height is
    // still the 30 px of its break, but its letters set 24, so it doesn't take the big first
    // line's place in its line; it centres by its own styles (the break's 84 px is the largest).
    let mut t = text("Ag\nAg\nAg", &f, 84.0);
    t.style.line_height = LineHeight::Pixels(30.0);
    let (mut head, mut small) = (t.style.clone(), t.style.clone());
    head.font_size = 100.0;
    (small.font_size, small.line_height) = (12.0, LineHeight::Pixels(24.0));
    t.runs = vec![figcraft_doc::StyleRun { start: 0, end: 2, style: head }, figcraft_doc::StyleRun { start: 3, end: 5, style: small }];
    let l = layout(&t, None, None);
    let line = &l.lines[1];
    let lean = (f.ascent - f.descent) * 84.0 / f.upem / 2.0;
    assert!((line.baseline - (line.top + line.height / 2.0) - lean).abs() < 1e-9, "mixed pixel heights: baseline {}", line.baseline);
}

/// The system's text layout takes a letter's width as the font gives it, off the advance grid.
#[test]
fn system_text_advances_by_the_fonts_exact_widths() {
    let Some(f) = face() else { return };
    // A letter whose width isn't on the grid of 1024 steps per em (any font on another grid has one).
    let off = |c: char| {
        let ems = f.advance(f.glyph_for(c)) * 1024.0 / f.upem;
        f.has_char(c) && (ems - ems.round()).abs() > 0.2
    };
    let Some(c) = ('a'..='z').find(|c| off(*c)) else { return };
    let mut t = text(&c.to_string().repeat(40), &f, 100.0);
    let width = |t: &TextData| layout(t, None, None).glyphs.iter().map(|g| g.advance).sum::<f64>();
    let grid = width(&t);
    t.system_text = true;
    let l = layout(&t, None, None);
    let g = &l.glyphs[0];
    let own = (g.face.advance_at(g.gid, &g.coords) + g.face.advance_fraction(g.gid, &g.coords, true)) * 100.0 / g.face.upem;
    // Kerning between two of the same letter, if any, is the same all along.
    let kerned = l.glyphs.iter().take(39).map(|g| g.advance).fold(f64::NAN, f64::min) - own;
    assert!((l.glyphs[39].advance - own).abs() < 1e-3, "{} for a letter {own} wide", l.glyphs[39].advance);
    assert!((width(&t) - 40.0 * own - 39.0 * kerned).abs() < 0.05 && (width(&t) - grid).abs() > 0.1, "{} against {grid} on the grid", width(&t));
}

/// So too in a variable font that keeps its advances' variations with its outlines.
#[test]
fn system_text_advances_by_exact_widths_varied_with_the_outlines() {
    let family = "System Exact Variable";
    load_font_bytes(crate::fontdb::fallback_tests::synthetic_variable_font(family, 500, 52));
    let f = find_face(family, "Regular").unwrap();
    let mut t = text("n", &f, 100.0);
    t.system_text = true;
    // A fifth of the way: 10.4 font units wider, which shaping rounds.
    t.style.variations.insert("wght".into(), 500.0);
    let g = &layout(&t, None, None).glyphs[0];
    assert_eq!(g.face.advance_at(g.gid, &g.coords).round(), 510.0);
    assert!((g.advance - 51.04).abs() < 1e-3, "{}", g.advance);
}

/// The system's lines end past the last letter's own spacing: right-aligned text stops that far
/// from its edge and a box around it is that much wider.
#[test]
fn system_text_counts_the_spacing_after_the_last_letter() {
    let Some(f) = face() else { return };
    let mut t = text("Wide", &f, 20.0);
    t.style.letter_spacing = LetterSpacing::Pixels(6.0);
    t.align_h = figcraft_doc::TextAlignH::Right;
    t.auto_resize = TextAutoResize::Height;
    let end = |t: &TextData| {
        let l = layout(t, Some(200.0), None);
        (l.lines[0].x + l.lines[0].width, l.glyphs.last().map_or(0.0, |g| g.x + g.advance), l.lines[0].width)
    };
    let (_, letter, width) = end(&t);
    t.system_text = true;
    let (line, moved, wider) = end(&t);
    assert!((line - 200.0).abs() < 1e-9, "{line}");
    assert!((letter - moved - 6.0).abs() < 0.1 && (wider - width - 6.0).abs() < 0.1, "{letter} → {moved}, {width} → {wider}");
    // A letter and its accent are one, with the spacing of both after it.
    t.characters = "Wide\u{301}".into();
    let spaced = layout(&t, Some(200.0), None);
    let all: f64 = spaced.glyphs.iter().map(|g| g.advance).sum();
    assert!((spaced.lines[0].width - all).abs() < 1e-3, "{} for letters {all} wide", spaced.lines[0].width);
}

/// Text set in the width it was measured at stays on one line, and breaks in anything narrower:
/// the spacing after a line's last letter takes room there too.
#[test]
fn system_text_wraps_at_the_width_it_measures() {
    let Some(f) = face() else { return };
    for spacing in [-2.0, 0.0, 3.0] {
        let mut t = text("abcd efgh", &f, 20.0);
        (t.style.letter_spacing, t.system_text) = (LetterSpacing::Pixels(spacing), true);
        t.auto_resize = TextAutoResize::WidthAndHeight;
        let width = layout(&t, None, None).lines[0].width;
        t.auto_resize = TextAutoResize::Height;
        let lines = |w: f64| layout(&t, Some(w), None).lines.len();
        assert_eq!((lines(width), lines(width - 0.5)), (1, 2), "spacing {spacing}, {width} wide");
    }
}

/// A justified line fills its box with the spacing after its last letter in it, as the system's do.
#[test]
fn system_text_is_justified_with_the_spacing_after_its_last_letter() {
    let Some(f) = face() else { return };
    let mut t = text("Aa Bb Cc", &f, 20.0);
    t.auto_resize = TextAutoResize::Height;
    t.align_h = figcraft_doc::TextAlignH::Justified;
    t.style.letter_spacing = LetterSpacing::Pixels(3.0);
    for system in [false, true] {
        t.system_text = system;
        let two_words = layout(&TextData { characters: "Aa Bb".into(), ..t.clone() }, None, None).width;
        let l = layout(&t, Some(two_words + 5.0), None);
        let line = &l.lines[0];
        assert_eq!((l.lines.len(), line.char_end), (2, 6), "wraps after two words");
        let last = l.glyphs.iter().rfind(|g| g.char_start == 4).unwrap();
        // Both fill the box: one with its last letter, the other with that letter's spacing too.
        let past = last.x + last.advance - two_words - 5.0;
        let want = if system { 0.0 } else { 3.0 };
        assert!((past - want).abs() < 1e-9, "system {system}: the last letter and its spacing end {past} past the box");
    }
}

/// Typing on an empty last line leaves its baseline where it was, however its height is set.
#[test]
fn a_system_texts_empty_line_stands_where_its_letters_will() {
    let Some(f) = face() else { return };
    for line_height in [LineHeight::Auto, LineHeight::Percent(150.0), LineHeight::Pixels(40.0)] {
        for size in [9.0, 12.0, 17.0, 40.3] {
            let baseline = |s: &str| {
                let mut t = text(s, &f, size);
                (t.style.line_height, t.system_text) = (line_height, true);
                layout(&t, None, None).lines[1].baseline
            };
            let (empty, typed) = (baseline("A\n"), baseline("A\nA"));
            assert!((empty - typed).abs() < 1e-9, "{line_height:?} at {size} px: {empty}, then {typed}");
        }
    }
}

/// Auto-width text is a whole number of pixels wide; the system centres its lines in that box.
#[test]
fn system_text_is_centred_in_its_whole_pixel_box() {
    let Some(f) = face() else { return };
    // The two texts can't both be a whole number of pixels wide.
    for s in ["il", "ill"] {
        let mut t = text(s, &f, 17.3);
        t.align_h = figcraft_doc::TextAlignH::Center;
        t.system_text = true;
        let natural = layout(&t, None, None).width;
        let l = layout(&t, Some(natural.ceil()), None);
        assert!((l.lines[0].x - (natural.ceil() - natural) / 2.0).abs() < 1e-9, "{s}: {} in {}", l.lines[0].x, natural.ceil());
    }
}

/// The system keeps the descent, in whole pixels, under the baseline and the rest of a line above.
#[test]
fn system_text_stands_on_its_fonts_whole_descent() {
    let Some(f) = face() else { return };
    for size in [9.0, 12.0, 17.0, 40.0] {
        for percent in [110.0, 150.0] {
            let mut t = text("Tall\nlines", &f, size);
            t.style.line_height = LineHeight::Percent(percent);
            t.system_text = true;
            let l = layout(&t, None, None);
            let descent = (f.descent * size / f.upem).round();
            for line in &l.lines {
                assert!((line.top + line.height - line.baseline - descent).abs() < 1e-9, "{size} px at {percent}%: {line:?}, descent {descent}");
            }
        }
    }
    // In a line of a height given in pixels the font is centred, by its whole ascent and descent.
    let mut t = text("Pixels", &f, 12.0);
    (t.style.line_height, t.system_text) = (LineHeight::Pixels(40.0), true);
    let [up, down] = [f.ascent, f.descent].map(|v| (v * 12.0 / f.upem).round());
    let baseline = layout(&t, None, None).lines[0].baseline;
    assert!((baseline - (40.0 - up - down) / 2.0 - up).abs() < 1e-9, "{baseline}");
}

/// Text centred in a box of another height than its lines has its capitals in the middle of it, the
/// first baseline on the nearest whole pixel.
#[test]
fn system_text_in_a_taller_box_centres_its_capitals() {
    let Some(f) = face() else { return };
    let mut moved = 0;
    for size in 9..40 {
        for height in [60.0, 61.0, 80.5] {
            let size = f64::from(size);
            let mut t = text("Key", &f, size);
            t.system_text = true;
            (t.auto_resize, t.align_v) = (figcraft_doc::TextAutoResize::None, figcraft_doc::TextAlignV::Middle);
            let n = figcraft_doc::Node::new(figcraft_doc::NodeId(1), figcraft_doc::NodeKind::Text(t.into()), "t", 100.0, height);
            let (l, dy) = crate::layout_node(&n).unwrap();
            let caps = f.cap_height * size / f.upem;
            let baseline = dy + l.lines[0].baseline;
            assert!((baseline - ((height + caps) / 2.0 + 0.5).floor()).abs() < 1e-9, "{size} px in {height}: {baseline}");
            moved += usize::from(((height - l.height) / 2.0 - dy).abs() > 0.5);
        }
    }
    assert!(moved > 0, "some lines stand elsewhere than by their ascent and descent");
}

/// Its first line is on a whole pixel of its box also where the line has a height given in pixels.
#[test]
fn system_text_of_a_set_line_height_stands_on_a_whole_pixel() {
    let Some(f) = face() else { return };
    for size in [11.0, 14.0, 17.0] {
        let mut t = text("Key", &f, size);
        (t.style.line_height, t.system_text) = (LineHeight::Pixels(21.0), true);
        t.auto_resize = figcraft_doc::TextAutoResize::WidthAndHeight;
        let n = figcraft_doc::Node::new(figcraft_doc::NodeId(1), figcraft_doc::NodeKind::Text(t.into()), "t", 100.0, 21.0);
        let (l, dy) = crate::layout_node(&n).unwrap();
        let baseline = dy + l.lines[0].baseline;
        assert!((baseline - baseline.round()).abs() < 1e-9, "{size} px: {baseline}");
    }
}

/// A line wider than its box starts at the box's side, however it is aligned.
#[test]
fn system_text_wider_than_its_box_starts_at_its_side() {
    let Some(f) = face() else { return };
    for align in [figcraft_doc::TextAlignH::Center, figcraft_doc::TextAlignH::Right] {
        let mut t = text("Unbreakable", &f, 20.0);
        (t.align_h, t.system_text) = (align, true);
        let l = layout(&t, Some(10.0), None);
        assert_eq!(l.lines[0].x, 0.0, "{align:?}");
    }
}

/// Where the first baseline of system text of the runs `runs` (size, line height) is in a box 90 high.
fn mixed_baseline(f: &Face, runs: [(f64, LineHeight); 2], align: figcraft_doc::TextAlignV) -> f64 {
    let mut t = text("AbCd", f, runs[0].0);
    (t.system_text, t.auto_resize, t.align_v) = (true, TextAutoResize::None, align);
    t.style.line_height = runs[0].1;
    let mut second = t.style.clone();
    (second.font_size, second.line_height) = runs[1];
    t.runs.push(figcraft_doc::StyleRun { start: 2, end: 4, style: second });
    let n = figcraft_doc::Node::new(figcraft_doc::NodeId(1), figcraft_doc::NodeKind::Text(t.into()), "t", 200.0, 90.0);
    let (l, dy) = crate::layout_node(&n).unwrap();
    dy + l.lines[0].baseline
}

/// A line of several sizes or kinds of line height stands where it does whichever run comes first.
#[test]
fn a_lines_baseline_doesnt_go_by_its_first_run() {
    let Some(f) = face() else { return };
    let (px, pct) = (LineHeight::Pixels(60.0), LineHeight::Percent(150.0));
    for align in [figcraft_doc::TextAlignV::Top, figcraft_doc::TextAlignV::Middle] {
        for [a, b] in [[(12.0, px), (40.0, px)], [(12.0, pct), (40.0, pct)], [(20.0, pct), (20.0, px)]] {
            let (one, other) = (mixed_baseline(&f, [a, b], align), mixed_baseline(&f, [b, a], align));
            assert_eq!(one, other, "{a:?} and {b:?}, {align:?}");
        }
    }
}

/// Trimmed to its capitals, a line in the middle of its box isn't moved again to centre them.
#[test]
fn a_trimmed_line_is_centred_once() {
    let Some(f) = face() else { return };
    let mut t = text("Key", &f, 200.0);
    (t.system_text, t.auto_resize, t.align_v) = (true, TextAutoResize::None, figcraft_doc::TextAlignV::Middle);
    (t.leading_trim, t.style.line_height) = (figcraft_doc::LeadingTrim::CapHeight, LineHeight::Pixels(300.0));
    let n = figcraft_doc::Node::new(figcraft_doc::NodeId(1), figcraft_doc::NodeKind::Text(t.into()), "t", 900.0, 600.0);
    let (l, dy) = crate::layout_node(&n).unwrap();
    let wanted = (600.0 + f.cap_height * 200.0 / f.upem) / 2.0;
    assert!((dy + l.lines[0].baseline - wanted).abs() <= 1.0, "{} for {wanted}", dy + l.lines[0].baseline);
}
