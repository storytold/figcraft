//! Line breaks a file saved with its text (an imported `.fig`'s layout): followed while the text
//! and its box are as saved, so a font whose advances differ slightly from the file's doesn't move
//! a word to the next line or split one, and dropped by any edit that could change the wrap.

use std::sync::Arc;

use figcraft_doc::{TextAlignH, TextAutoResize, TextData};
use figcraft_geom::Shape;

use super::{db, layout, layout_cached, scan_system_fonts};

/// A 20 px auto-height text in the default face; None (skip) on a machine without fonts.
fn text(s: &str) -> Option<TextData> {
    scan_system_fonts();
    let f = db().write().unwrap().default_face()?;
    let mut t = TextData::new(s);
    (t.style.font_family, t.style.font_style) = (f.family.clone(), f.style.clone());
    t.style.font_size = 20.0;
    t.auto_resize = TextAutoResize::Height;
    Some(t)
}

/// How wide `s` sets on one line.
fn width(t: &TextData, s: &str) -> f64 {
    layout(&TextData { characters: s.into(), auto_resize: TextAutoResize::WidthAndHeight, ..t.clone() }, None, None).width
}

fn lines(t: &TextData, w: f64) -> Vec<String> {
    let chars: Vec<char> = t.characters.chars().collect();
    layout(t, Some(w), None).lines.iter().map(|l| chars.get(l.char_start..l.char_end).unwrap_or(&[]).iter().collect()).collect()
}

#[test]
fn saved_breaks_keep_a_word_our_metrics_would_push_to_the_next_line() {
    let Some(mut t) = text("Lorem ipsum a") else { return };
    // A box 1% narrower than "Lorem ipsum": the file's font fitted it, ours doesn't.
    let w = width(&t, "Lorem ipsum") * 0.99;
    assert_eq!(lines(&t, w), ["Lorem ", "ipsum a"], "unhinted, the word wraps early");
    t.save_breaks(vec![12], w);
    assert_eq!(lines(&t, w), ["Lorem ipsum ", "a"]);
}

#[test]
fn saved_breaks_keep_a_word_whole_in_a_narrow_box() {
    let Some(mut t) = text("Followers") else { return };
    let w = width(&t, "Followers") * 0.99;
    assert_eq!(lines(&t, w).len(), 2, "unhinted, the word splits");
    t.save_breaks(vec![], w);
    assert_eq!(lines(&t, w), ["Followers"]);
}

#[test]
fn saved_breaks_stop_applying_after_a_layout_edit_or_resize() {
    let Some(mut t) = text("Lorem ipsum a") else { return };
    let w = width(&t, "Lorem ipsum") * 0.99;
    t.save_breaks(vec![12], w);
    // Links and vertical settings don't move breaks: the saved ones still hold.
    let mut painted = t.clone();
    painted.style.link = Some("https://example.com".into());
    painted.paragraph_spacing = 8.0;
    assert_eq!(lines(&painted, w), ["Lorem ipsum ", "a"]);
    let mut typed = t.clone();
    typed.characters = "Lorem ipsum ab".into();
    let mut sized = t.clone();
    sized.style.font_size = 21.0;
    for (edited, why) in [(&typed, "chars"), (&sized, "size")] {
        assert_eq!(edited.saved_breaks_for(w), None, "{why}");
    }
    assert_eq!(lines(&typed, w), ["Lorem ", "ipsum ab"]);
    assert_eq!(t.saved_breaks_for(w + 1.0), None, "another box width");
    // Hinted and unhinted texts are told apart by the layout cache.
    let plain = TextData { saved_breaks: None, ..t.clone() };
    assert!(!Arc::ptr_eq(&layout_cached(&t, Some(w), None), &layout_cached(&plain, Some(w), None)));
}

#[test]
fn saved_breaks_that_would_overflow_the_box_are_dropped() {
    let Some(mut t) = text("Lorem ipsum a") else { return };
    // 10% narrower: a font that much wider isn't the one the file was laid out with.
    let w = width(&t, "Lorem ipsum") * 0.9;
    let own = lines(&t, w);
    t.save_breaks(vec![12], w);
    assert_eq!(lines(&t, w), own);
}

/// Where the glyphs' outlines reach horizontally (layout coordinates).
fn ink_x(l: &crate::TextLayout) -> (f64, f64) {
    let boxes = l.glyphs.iter().map(|g| g.path().bounding_box()).filter(|r| r.width() > 0.0);
    boxes.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), r| (a.min(r.x0), b.max(r.x1)))
}

/// Where `glyphs`' outlines reach vertically (layout coordinates).
fn ink_y_of(glyphs: &[crate::Glyph]) -> (f64, f64) {
    let boxes = glyphs.iter().map(|g| g.path().bounding_box()).filter(|r| r.height() > 0.0);
    boxes.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), r| (a.min(r.y0), b.max(r.y1)))
}

fn ink_y(l: &crate::TextLayout) -> (f64, f64) {
    ink_y_of(&l.glyphs)
}

#[test]
fn a_raised_glyph_drawn_closer_together_keeps_its_rise_in_proportion() {
    let Some(t) = text("Lorem λжλ dolor λж") else { return };
    let mut t = missing_font(&t);
    t.style.font_size = 40.0;
    t.auto_resize = TextAutoResize::Truncate;
    // Raised above their baselines: letters a font seldom has superscripts for, so they are
    // shrunk and shifted up.
    t.set_position(6, 9, figcraft_doc::TextPosition::Superscript);
    t.set_position(16, 18, figcraft_doc::TextPosition::Superscript);
    let w = width(&t, "Lorem λжλ");
    let starts: Vec<usize> = layout(&t, Some(w), None).lines.iter().skip(1).map(|l| l.char_start).collect();
    t.save_breaks(starts.clone(), w);
    let all = layout(&t, Some(w), None);
    let rise = |l: &crate::TextLayout| -> Vec<f64> {
        let per_line = l.lines.iter().map(|line| (line.baseline, l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[])));
        per_line.flat_map(|(baseline, gs)| gs.iter().map(move |g| baseline - g.y)).collect()
    };
    if rise(&all).iter().all(|r| r.abs() < 1.0) {
        return; // The stand-in has superscript glyphs of its own: nothing is raised.
    }
    // The file's own font fitted the lines in a box 15% shorter.
    let h = all.height * 0.85;
    t.save_breaks_in(starts, w, h);
    let l = layout(&t, Some(w), Some(h));
    assert!(!l.truncated && l.lines.len() == all.lines.len());
    let k = l.height / all.height;
    for (r, all_r) in rise(&l).into_iter().zip(rise(&all)) {
        assert!((r - all_r * k).abs() < 1e-6, "raised {r}, unsqueezed {all_r}, k {k}");
    }
    let ((top, foot), (all_top, all_foot)) = (ink_y(&l), ink_y(&all));
    assert!(foot <= all_foot * k + 0.5 && top >= all_top * k - 0.5, "ink {top}..{foot}, unsqueezed {all_top}..{all_foot}, k {k}");
}

#[test]
fn an_auto_width_text_in_a_stand_in_keeps_to_the_width_its_file_saved() {
    let Some(t) = text("Lorem ipsum") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::WidthAndHeight;
    let own = layout(&t, None, None);
    // The file's own font set it 10% narrower than the stand-in does.
    let (w, h) = (own.width * 0.9, own.height);
    t.save_size(w, h);
    let l = layout(&t, Some(w), Some(h));
    let (x0, x1) = ink_x(&l);
    assert!(l.width <= w + 1e-6 && x0 >= -1.0 && x1 <= w + 1.0, "ink {x0}..{x1}, width {} in a box {w} wide", l.width);
    // Edited, the text takes its own measure again.
    let edited = TextData { characters: "Lorem ipsum!".into(), ..t.clone() };
    assert!(layout(&edited, Some(w), Some(h)).width > w);
}

#[test]
fn an_auto_width_text_cut_at_its_line_limit_in_a_stand_in_keeps_its_ellipsis_in_the_width_its_file_saved() {
    let Some(t) = text("Lorem\ndolor sit amet\nconsectetur") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::WidthAndHeight;
    t.max_lines = 2;
    let own = layout(&t, None, None);
    assert!(own.truncated && own.lines.len() == 2, "the text is cut after two lines");
    // The file's own font set it 10% narrower than the stand-in does.
    let (w, h) = (own.width * 0.9, own.height);
    t.save_size(w, h);
    let l = layout(&t, Some(w), Some(h));
    assert!(l.truncated && l.lines.len() == 2);
    let last = l.lines.last().map(|line| l.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[])).unwrap_or(&[]);
    let ellipsis = last.last().expect("the last line draws");
    assert_eq!(ellipsis.char_start, ellipsis.char_end, "the last line ends in an ellipsis");
    assert!(ellipsis.x + ellipsis.advance <= w + 1e-6, "the ellipsis ends at {} in a box {w} wide", ellipsis.x + ellipsis.advance);
    let (x0, x1) = ink_x(&l);
    assert!(l.width <= w + 1e-6 && x0 >= -1.0 && x1 <= w + 1.0, "ink {x0}..{x1}, width {} in a box {w} wide", l.width);
}

#[test]
fn a_stand_in_ellipsis_wider_than_the_width_its_file_saved_is_condensed_to_it() {
    let Some(t) = text("Lo\nrem") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::WidthAndHeight;
    t.max_lines = 1;
    let own = layout(&t, None, None);
    assert!(own.truncated, "the text is cut after one line");
    // The file's own, narrower font set the text in less than the stand-in's ellipsis alone.
    let (w, h) = (width(&t, "\u{2026}") * 0.5, own.height);
    t.save_size(w, h);
    let l = layout(&t, Some(w), Some(h));
    assert!(l.truncated);
    let ellipsis = l.glyphs.last().expect("the ellipsis draws");
    assert_eq!(ellipsis.char_start, ellipsis.char_end, "the line ends in an ellipsis");
    let (x0, x1) = ink_x(&l);
    assert!(l.width <= w + 1e-6 && x0 >= -1.0 && x1 <= w + 1.0, "ink {x0}..{x1}, width {} in a box {w} wide", l.width);
}

#[test]
fn an_auto_height_text_in_a_stand_in_keeps_to_the_height_its_file_saved() {
    let Some(t) = text("Lorem ipsum dolor sit") else { return };
    let mut t = missing_font(&t);
    let w = width(&t, "Lorem ipsum");
    let all = layout(&t, Some(w), None);
    assert!(all.lines.len() > 1, "the text wraps");
    // The file's own font fitted the lines in a box 10% shorter.
    let h = all.height * 0.9;
    t.save_size(w, h);
    let l = layout(&t, Some(w), Some(h));
    assert_eq!(l.lines.len(), all.lines.len());
    assert!(l.height <= h + 0.5, "{} in a box {h} tall", l.height);
    let k = l.height / all.height;
    let ((top, foot), (all_top, all_foot)) = (ink_y(&l), ink_y(&all));
    assert!(foot <= all_foot * k + 0.5 && top >= all_top * k - 0.5, "ink {top}..{foot}, unsqueezed {all_top}..{all_foot}, k {k}");
    // At another width the saved size no longer holds: the text takes its own height.
    assert!(layout(&t, Some(w + 1.0), Some(h)).height > h + 0.5);
}

#[test]
fn an_auto_height_text_cut_at_its_line_limit_in_a_stand_in_draws_its_ellipsis_as_short_as_its_lines() {
    let Some(t) = text("Lorem ipsum dolor sit amet consectetur adipiscing") else { return };
    let mut t = missing_font(&t);
    t.max_lines = 2;
    let w = width(&t, "Lorem ipsum");
    let all = layout(&t, Some(w), None);
    assert!(all.truncated && all.lines.len() == 2, "the text is cut after two lines");
    // The file's own font fitted the two lines in a box 10% shorter.
    let h = all.height * 0.9;
    t.save_size(w, h);
    let l = layout(&t, Some(w), Some(h));
    assert!(l.truncated && l.lines.len() == 2);
    assert!(l.height <= h + 0.5, "{} in a box {h} tall", l.height);
    let k = l.height / all.height;
    // Every glyph, the ellipsis and the chars the last line borrows from the cut line included,
    // is drawn as short as the lines.
    for g in &l.glyphs {
        let sy = g.warp.as_coeffs()[3];
        assert!((sy - k).abs() < 1e-9, "glyph {} drawn {sy} tall, the lines {k}", g.gid);
    }
    let ((top, foot), (all_top, all_foot)) = (ink_y(&l), ink_y(&all));
    assert!(foot <= all_foot * k + 0.5 && top >= all_top * k - 0.5, "ink {top}..{foot}, unsqueezed {all_top}..{all_foot}, k {k}");
    assert!(foot <= h + 0.5, "ink to {foot} in a box {h} tall");
}

#[test]
fn an_underline_drawn_closer_together_shrinks_with_its_line() {
    let Some(t) = text("Lorem ipsum dolor sit") else { return };
    let mut t = missing_font(&t);
    t.style.font_size = 40.0;
    t.style.decoration = figcraft_doc::TextDecoration::Underline;
    t.style.set_look(|l| l.skip_ink = false);
    let w = width(&t, "Lorem ipsum");
    let all = layout(&t, Some(w), None);
    t.save_size(w, all.height * 0.85);
    let l = layout(&t, Some(w), Some(all.height * 0.85));
    let k = l.height / all.height;
    assert!(k < 0.9 && l.decorations.len() == all.decorations.len() && !l.decorations.is_empty());
    // Each underline is as much thinner and nearer its baseline as its line is shorter.
    let baseline_of = |layout: &crate::TextLayout, y: f64| {
        layout.lines.iter().map(|line| line.baseline).fold(f64::NAN, |b, x| if b.is_nan() || (x - y).abs() < (b - y).abs() { x } else { b })
    };
    for (d, all_d) in l.decorations.iter().zip(&all.decorations) {
        assert!((d.rect.height() - all_d.rect.height() * k).abs() < 1e-6, "{} against {}", d.rect.height(), all_d.rect.height());
        let (off, all_off) = (d.rect.y0 - baseline_of(&l, d.rect.y0), all_d.rect.y0 - baseline_of(&all, all_d.rect.y0));
        assert!((off - all_off * k).abs() < 1e-6, "{off} below the baseline, unsqueezed {all_off}");
    }
}

/// `t` in a family no machine has, so it is drawn with a stand-in.
fn missing_font(t: &TextData) -> TextData {
    let mut t = t.clone();
    t.style.font_family = "Figcraft Missing Test Family".into();
    t
}

#[test]
fn saved_breaks_hold_with_a_stand_in_font_however_wide_it_sets() {
    let Some(t) = text("Lorem ipsum a") else { return };
    let mut t = missing_font(&t);
    // The stand-in sets "Lorem ipsum" 10% wider than the box: the file's own font fitted it.
    let w = width(&t, "Lorem ipsum") * 0.9;
    assert_ne!(lines(&t, w), ["Lorem ipsum ", "a"], "unhinted, the stand-in wraps by its own measure");
    t.save_breaks(vec![12], w);
    assert_eq!(lines(&t, w), ["Lorem ipsum ", "a"]);
    // The wider line is condensed into the box: its ink, its width and its carets stay inside it
    // whatever the alignment, so it doesn't run over the layers beside the box.
    // System text ends with its last letter's spacing, condensed with it.
    let aligned = [false, true].into_iter().flat_map(|system| [TextAlignH::Left, TextAlignH::Center, TextAlignH::Right].map(|a| (a, system)));
    for (align, system) in aligned {
        let mut t = TextData { align_h: align, system_text: system, ..t.clone() };
        if system {
            t.style.letter_spacing = figcraft_doc::LetterSpacing::Pixels(4.0);
            t.save_breaks(vec![12], w);
        }
        let l = layout(&t, Some(w), None);
        let (x0, x1) = ink_x(&l);
        assert!(x0 >= -1.0 && x1 <= w + 1.0, "{align:?}: ink {x0}..{x1} in a box {w} wide");
        assert!(l.lines.iter().all(|line| line.x >= -1e-6 && line.x + line.width <= w + 1e-6), "{align:?}");
        // Trailing spaces hang past the box as on any line; the visible chars' carets stay in it.
        let chars: Vec<char> = t.characters.chars().collect();
        let visible = l.glyphs.iter().filter(|g| chars.get(g.char_start).is_some_and(|c| !c.is_whitespace()));
        assert!(visible.into_iter().all(|g| g.x >= -1e-6 && g.x + g.advance <= w + 1e-6), "{align:?}");
    }
}

#[test]
fn a_truncating_label_in_a_stand_in_font_keeps_its_saved_line_and_no_ellipsis() {
    let Some(t) = text("Followers") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::Truncate;
    let w = width(&t, "Followers") * 0.9;
    let one_line = layout(&t, None, None).height;
    assert!(layout(&t, Some(w), Some(one_line)).truncated, "unhinted, the word splits and the second line is cut");
    t.save_breaks(vec![], w);
    let l = layout(&t, Some(w), Some(one_line));
    assert!(!l.truncated, "the file showed the whole word on one line");
    assert_eq!(l.lines.len(), 1);
    let (x0, x1) = ink_x(&l);
    assert!(x0 >= -1.0 && x1 <= w + 1.0, "ink {x0}..{x1} in a box {w} wide");
}

#[test]
fn more_paragraph_spacing_cuts_a_stand_ins_saved_lines_instead_of_drawing_them_closer() {
    let Some(t) = text("Lorem ipsum\ndolor sit") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::Truncate;
    let w = width(&t, "Lorem ipsum") + 1.0;
    let all = layout(&t, Some(w), None);
    assert_eq!(all.lines.len(), 2);
    // The file's own font fitted the two paragraphs in a box a little shorter.
    let h = all.height * 0.95;
    t.save_breaks_in(Vec::new(), w, h);
    assert!(!layout(&t, Some(w), Some(h)).truncated, "as saved, the lines fit the box");
    // Spaced further apart since, by a little: the lines would still fit drawn closer together,
    // but the saved height was for the paragraphs as they were, so the box cuts them as usual.
    let mut spaced = t.clone();
    spaced.paragraph_spacing = all.height * 0.05;
    assert!(spaced.saved_breaks_for(w).is_some(), "the saved line breaks still hold");
    assert_eq!(spaced.saved_breaks_height(w), None, "the saved height doesn't");
    let l = layout(&spaced, Some(w), Some(h));
    assert!(l.truncated, "the box cuts the spaced lines");
    assert!(l.glyphs.iter().all(|g| g.warp == figcraft_geom::Affine::IDENTITY), "nothing drawn closer together");
}

#[test]
fn a_truncating_text_in_a_stand_in_font_keeps_its_saved_lines_when_they_run_a_little_taller() {
    let Some(t) = text("Lorem ipsum dolor sit") else { return };
    let mut t = missing_font(&t);
    t.auto_resize = TextAutoResize::Truncate;
    let w = width(&t, "Lorem ipsum");
    let starts: Vec<usize> = layout(&t, Some(w), None).lines.iter().skip(1).map(|l| l.char_start).collect();
    assert!(!starts.is_empty(), "the text wraps");
    t.save_breaks(starts.clone(), w);
    let all = layout(&t, Some(w), None);
    // The file's own font fitted its lines in a box a little shorter than the stand-in sets them.
    let h = all.height * 0.95;
    t.save_breaks_in(starts.clone(), w, h);
    let unhinted = TextData { saved_breaks: None, ..t.clone() };
    assert!(layout(&unhinted, Some(w), Some(h)).truncated, "unhinted, the last line is cut");
    let l = layout(&t, Some(w), Some(h));
    assert!(!l.truncated, "the file showed every line");
    assert_eq!(l.lines.len(), all.lines.len());
    // Drawn closer together, every line stays inside the box.
    assert!(l.height <= h + 0.5, "{} in a box {h} tall", l.height);
    assert!(l.lines.iter().all(|line| line.top + line.height <= h + 0.5));
    assert!(l.glyphs.iter().all(|g| g.y <= h), "baselines inside the box");
    // The glyphs shrink with their lines: the ink keeps to the box as the stand-in's own lines
    // keep to theirs, instead of reaching past its foot or into the line below.
    let k = l.height / all.height;
    let ((top, foot), (all_top, all_foot)) = (ink_y(&l), ink_y(&all));
    assert!(foot <= all_foot * k + 0.5 && top >= all_top * k - 0.5, "ink {top}..{foot}, unsqueezed {all_top}..{all_foot}, k {k}");
    // Each line's ink stays as far from the next line's as the stand-in sets them, scaled.
    let line_ink = |layout: &crate::TextLayout, i: usize| {
        let line = &layout.lines[i];
        ink_y_of(layout.glyphs.get(line.glyph_start..line.glyph_end).unwrap_or(&[]))
    };
    for i in 1..l.lines.len() {
        let (gap, all_gap) = (line_ink(&l, i).0 - line_ink(&l, i - 1).1, line_ink(&all, i).0 - line_ink(&all, i - 1).1);
        assert!(gap >= all_gap * k - 0.5, "line {i}: ink {gap} apart, unsqueezed {all_gap}");
    }
    // A box resized shorter than the file saved it cuts the lines, as any truncating text's.
    assert!(layout(&t, Some(w), Some(h * 0.97)).truncated, "resized after opening");
    // Lines saved without their box's height get no allowance either.
    let mut no_height = t.clone();
    no_height.save_breaks(starts.clone(), w);
    assert!(layout(&no_height, Some(w), Some(h)).truncated);
    // A box with room for far fewer lines still cuts them.
    assert!(layout(&t, Some(w), Some(all.height / all.lines.len() as f64)).truncated);
    // In an installed font the box decides, as the file's own font did.
    let mut installed = TextData { style: text("").unwrap().style, ..t.clone() };
    installed.save_breaks_in(starts, w, h);
    let h = layout(&installed, Some(w), None).height * 0.95;
    assert!(layout(&installed, Some(w), Some(h)).truncated);
}

#[test]
fn saved_breaks_leave_hard_breaks_and_bad_starts_alone() {
    let Some(mut t) = text("Lorem ipsum a\nb") else { return };
    let w = width(&t, "Lorem ipsum") * 0.99;
    t.save_breaks(vec![12], w);
    assert_eq!(lines(&t, w), ["Lorem ipsum ", "a\n", "b"]);
    for junk in [vec![0], vec![12, 12], vec![15], vec![40]] {
        t.save_breaks(junk.clone(), w);
        assert_eq!(t.saved_breaks_for(w), None, "{junk:?}");
    }
}

#[test]
fn a_saved_size_stops_applying_after_a_size_edit() {
    let mut t = TextData { auto_resize: TextAutoResize::Height, ..TextData::new("One\nTwo") };
    t.save_size(100.0, 40.0);
    let mut painted = t.clone();
    painted.style.link = Some("https://example.com".into());
    assert_eq!(painted.saved_size_for(100.0), Some((100.0, 40.0)), "a link changes no size");
    assert_eq!(t.saved_size_for(120.0), None, "another box width");
    let mut spaced = t.clone();
    spaced.paragraph_spacing = 8.0;
    assert_eq!(spaced.saved_size_for(100.0), None, "paragraph spacing makes it taller");
    let fixed = TextData { auto_resize: TextAutoResize::None, ..t.clone() };
    assert_eq!(fixed.saved_size_for(100.0), None, "a fixed box has no auto size");
    t.save_size(f64::NAN, 40.0);
    assert_eq!(t.saved_size_for(100.0), None, "an unusable size");
}

/// A saved line of tightly spaced text wider than its box by more than the slack is wrapped anew,
/// its last letter's spacing not counted; the system's text, measured with it, fits.
#[test]
fn saved_lines_of_tight_text_are_measured_as_the_text_is() {
    let family = "Saved Tight Test";
    crate::load_font_bytes(crate::fontdb::fallback_tests::synthetic_font_with(family, 500, &[], &[]));
    let mut t = TextData::new("aaa aaa");
    (t.style.font_family, t.style.font_style, t.style.font_size) = (family.into(), "Regular".into(), 40.0);
    (t.style.letter_spacing, t.auto_resize) = (figcraft_doc::LetterSpacing::Pixels(-4.0), TextAutoResize::Height);
    // Three letters are 52 wide to the last one's end, 48 with its spacing; the slack ends at 49.4.
    let w = 47.0;
    for (system, held) in [(false, false), (true, true)] {
        t.system_text = system;
        t.save_breaks(vec![4], w);
        assert_eq!(lines(&t, w) == ["aaa ", "aaa"], held, "system {system}: {:?}", lines(&t, w));
    }
}
