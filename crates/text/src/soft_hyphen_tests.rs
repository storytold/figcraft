//! Soft hyphens (U+00AD, #3973): a line can break at one and then shows a hyphen; elsewhere it draws
//! nothing and changes nothing.

use super::*;
use figcraft_doc::{LetterSpacing, StyleRun, TextAlignH, TextCase, TextData, WrapStyle};

const WORD: &str = "Donaudampfschifffahrt";
const SOFT: &str = "Donau\u{AD}dampf\u{AD}schiff\u{AD}fahrt";

fn have_fonts() -> bool {
    scan_system_fonts();
    let found = db().write().unwrap().default_face().is_some();
    if !found {
        eprintln!("no fonts; skipping");
    }
    found
}

fn wrapping(s: &str) -> TextData {
    let mut t = TextData::new(s);
    t.auto_resize = TextAutoResize::Height;
    t.style.font_size = 24.0;
    t
}

/// The lines as they read on screen.
fn drawn(t: &TextData, l: &TextLayout) -> Vec<String> {
    let chars: Vec<char> = t.characters.chars().collect();
    l.lines.iter().map(|line| l.drawn_text(line, &chars, line.char_start..line.char_end).trim_end().to_string()).collect()
}

/// The width of `s` on one line.
fn width(s: &str) -> f64 {
    layout(&wrapping(s), None, None).width
}

/// The width of a line that ends in `part` and the hyphen of a soft hyphen. That hyphen isn't kerned
/// with the letter before it, as a typed one is ("f-" in Inter).
fn hyphenated(part: &str) -> f64 {
    width(part) + width("-")
}

#[test]
fn a_line_breaks_at_a_soft_hyphen_and_shows_a_hyphen() {
    if !have_fonts() {
        return;
    }
    let t = wrapping(SOFT);
    // Room for the longest part and its hyphen, not for two parts.
    let w = ["Donau", "dampf", "schiff", "fahrt"].map(hyphenated).into_iter().fold(0.0, f64::max) + 1.0;
    let l = layout(&t, Some(w), None);
    assert_eq!(drawn(&t, &l), ["Donau-", "dampf-", "schiff-", "fahrt"]);
    assert!(l.lines.iter().all(|line| line.width <= w && !line.splits_word), "{:?}", l.lines);
    let hyphen = &l.glyphs[l.lines[0].glyph_end - 1];
    assert_eq!((hyphen.char_start, hyphen.char_end), (5, 6), "the hyphen stands for the soft hyphen");
    assert!(hyphen.path().elements().len() > 1, "and is drawn");
    // Without soft hyphens the word breaks where the line is full, and says so.
    let plain = wrapping(WORD);
    let l = layout(&plain, Some(w), None);
    assert!(l.lines[0].splits_word && !l.lines.last().unwrap().splits_word);
    let chars: Vec<char> = WORD.chars().collect();
    assert_eq!(l.split_words(&chars), vec![0..chars.len()], "one word, however many lines it takes");
}

#[test]
fn a_soft_hyphen_no_line_breaks_at_is_invisible() {
    if !have_fonts() {
        return;
    }
    for case in [TextCase::Original, TextCase::Title, TextCase::Upper, TextCase::SmallCaps] {
        let (mut a, mut b) = (wrapping("Wave to VAVA donaudampf 'tis"), wrapping("\u{AD}W\u{AD}ave to V\u{AD}\u{AD}AVA donau\u{AD}dampf 'tis\u{AD}"));
        for t in [&mut a, &mut b] {
            t.style.case = case;
            t.style.letter_spacing = LetterSpacing::Pixels(3.0);
        }
        let (a, b) = (layout(&a, Some(1000.0), None), layout(&b, Some(1000.0), None));
        let glyphs = |l: &TextLayout| l.glyphs.iter().map(|g| (g.gid, g.x, g.advance)).collect::<Vec<_>>();
        assert_eq!(glyphs(&a), glyphs(&b), "{case:?}: kerning, letter spacing and case as without them");
        assert_eq!((a.width, a.lines.len()), (b.width, b.lines.len()), "{case:?}");
    }
}

/// The hyphen needs room too: without it the line breaks at the soft hyphen before, or inside the part.
#[test]
fn a_hyphen_with_no_room_moves_the_break() {
    if !have_fonts() {
        return;
    }
    let t = wrapping("Donau\u{AD}dampf\u{AD}schiff");
    let l = layout(&t, Some(width("Donaudampf") + 0.5), None);
    assert_eq!(drawn(&t, &l)[0], "Donau-");
    let t = wrapping("Donau\u{AD}dampf");
    let w = width("Donau") + 0.5;
    let l = layout(&t, Some(w), None);
    assert!(l.lines.iter().all(|line| line.width <= w), "{:?}", drawn(&t, &l));
    assert!(l.lines[0].splits_word && drawn(&t, &l)[1].ends_with('-'), "{:?}", drawn(&t, &l));
    // Narrower than a letter and its hyphen: one letter a line, and it ends.
    let l = layout(&t, Some(1.0), None);
    assert_eq!(l.lines.last().unwrap().char_end, t.characters.chars().count());
}

/// "fl" is one glyph in many fonts: a soft hyphen in it still breaks the line.
#[test]
fn a_ligature_opens_at_a_soft_hyphen() {
    if !have_fonts() {
        return;
    }
    let t = wrapping("Auf\u{AD}lage");
    let l = layout(&t, Some(hyphenated("Auf") + 0.5), None);
    assert_eq!(drawn(&t, &l)[0], "Auf-");
}

#[test]
fn carets_and_selections_pass_over_soft_hyphens() {
    if !have_fonts() {
        return;
    }
    let t = wrapping(SOFT);
    let one = layout(&t, Some(1000.0), None);
    // On one line the places before and after a soft hyphen are the same.
    assert_eq!(one.caret(5), one.caret(6));
    assert!(one.caret(4).0 < one.caret(5).0 && one.caret(6).0 < one.caret(7).0);
    let end = one.caret(t.characters.chars().count()).0;
    assert!(one.selection_rects(4, 7).iter().all(|r| r.x1 < end), "a selection over one stays by its letters");
    // Arrows go over it in one press, both ways.
    assert_eq!([caret_step(SOFT, 4, true, None), caret_step(SOFT, 5, true, None), caret_step(SOFT, 6, true, None)], [6, 7, 7]);
    assert_eq!([caret_step(SOFT, 7, false, None), caret_step(SOFT, 6, false, None), caret_step(SOFT, 5, false, None)], [6, 4, 4]);
    // Backspace and Delete still take it alone.
    assert_eq!((backspace_step(SOFT, 6), grapheme_step(SOFT, 5, true)), (5, 6));
    // Where the line breaks, the caret before the soft hyphen is before the drawn hyphen.
    let l = layout(&t, Some(hyphenated("Donau") + 1.0), None);
    let hyphen = &l.glyphs[l.lines[0].glyph_end - 1];
    assert_eq!(l.caret(5), (hyphen.x, 0));
    assert_eq!(l.caret(6).1, 1);
    // A drawn hyphen is a step of its own.
    let step = |i: usize, forward: bool| caret_step(SOFT, i, forward, Some(&l));
    assert_eq!([step(4, true), step(5, true), step(6, false), step(5, false)], [5, 6, 5, 4]);
}

/// Where not even one letter and its hyphen fit, the line ends without the hyphen and says so.
#[test]
fn a_hyphen_that_never_fits_is_not_drawn() {
    if !have_fonts() {
        return;
    }
    for s in ["i\u{AD}wide", "i\u{AD}\u{AD}wide", "i\u{301}\u{AD}wide"] {
        let t = wrapping(s);
        let w = width(s.split('\u{AD}').next().unwrap()) + 0.5;
        let l = layout(&t, Some(w), None);
        assert!(l.lines[0].width <= w && l.lines[0].splits_word, "{s:?}: {:?}", l.lines[0]);
        assert!(drawn(&t, &l).iter().all(|line| !line.is_empty() && !line.contains('-')), "{s:?}: {:?}", drawn(&t, &l));
        let chars: Vec<char> = s.chars().collect();
        assert_eq!(l.split_words(&chars), vec![0..chars.len()], "{s:?}");
    }
}

/// A soft hyphen that draws nothing makes no line of its own, however narrow the box.
#[test]
fn a_leading_soft_hyphen_makes_no_blank_line() {
    if !have_fonts() {
        return;
    }
    for (plain, soft) in [("W", "\u{AD}W"), ("WW", "\u{AD}\u{AD}WW"), ("a W", "a \u{AD}W")] {
        for w in [1.0, width("W") * 0.5] {
            let (a, b) = (wrapping(plain), wrapping(soft));
            let (la, lb) = (layout(&a, Some(w), None), layout(&b, Some(w), None));
            assert_eq!(drawn(&a, &la), drawn(&b, &lb), "{soft:?} {w}");
            assert_eq!(la.height, lb.height, "{soft:?} {w}");
        }
    }
    // At an ordinary width too, the space before one ends its line.
    let t = wrapping("wide \u{AD}word");
    let l = layout(&t, Some(width("word") + 0.5), None);
    assert_eq!((l.lines.len(), l.lines[0].char_end), (2, 5), "{:?}", drawn(&t, &l));
}

/// Spaces stay positioned glyphs in the clipboard layout while soft hyphens hidden between them
/// do not get glyph entries.
#[test]
fn layout_with_spaces_keeps_spaces_and_hides_soft_hyphens() {
    if !have_fonts() {
        return;
    }
    let t = wrapping("one two\u{AD} six");
    let l = layout_with_spaces(&t, None, None);
    let chars: Vec<char> = t.characters.chars().collect();
    let spaces: Vec<usize> = chars.iter().enumerate().filter(|(_, c)| **c == ' ').map(|(i, _)| i).collect();
    assert_eq!(spaces, [3, 8]);
    for &i in &spaces {
        assert!(l.glyphs.iter().any(|g| g.char_start == i && g.char_end == i + 1), "space {i} has a glyph");
    }
    let soft = chars.iter().position(|c| *c == '\u{AD}').unwrap();
    assert!(!l.glyphs.iter().any(|g| g.char_start <= soft && soft < g.char_end), "hidden soft hyphen {soft} draws no glyph");
}

#[test]
fn an_ellipsis_replaces_the_hyphen() {
    if !have_fonts() {
        return;
    }
    let mut t = wrapping(SOFT);
    t.auto_resize = TextAutoResize::Truncate;
    t.max_lines = 1;
    let l = layout(&t, Some(hyphenated("Donau") + 1.0), Some(500.0));
    assert!(l.truncated && l.lines.len() == 1 && !l.lines[0].splits_word);
    assert!(!drawn(&t, &l)[0].contains('-'), "{:?}", drawn(&t, &l));
}

/// Text run on from the line cut after the last one shown leaves that line's own hyphen out.
#[test]
fn an_ellipsis_follows_no_hyphen_of_the_line_it_cuts() {
    if !have_fonts() {
        return;
    }
    let mut t = wrapping("Donau\u{AD}da\u{AD}dampfschiff");
    t.auto_resize = TextAutoResize::Truncate;
    t.max_lines = 1;
    let w = width("Donaudampfschiff") + 50.0;
    t.save_breaks(vec![6, 9], w);
    let l = layout(&t, Some(w), Some(500.0));
    assert!(l.truncated && l.lines.len() == 1);
    assert!(l.glyphs.iter().any(|g| g.char_start == 7), "the next line's letters fill the line");
    assert!(!l.glyphs.iter().any(|g| g.char_start == 8 && g.char_end > 8), "without its hyphen");
}

/// Saved line breaks are given up where the hyphen a line would end with has no room.
#[test]
fn a_saved_break_draws_no_hyphen_past_the_box() {
    if !have_fonts() {
        return;
    }
    let mut t = wrapping("i\u{AD}W");
    let w = width("i") + 0.5;
    t.save_breaks(vec![2], w);
    // (A font standing in for one that isn't installed keeps them, its lines condensed to the box.)
    let l = layout(&t, Some(w), None);
    assert!(l.lines[0].width <= w + 0.01, "{:?} in {w}: {:?}", l.lines[0], drawn(&t, &l));
    // Where it has room they hold.
    let mut t = wrapping("Donau\u{AD}dampf");
    let w = width("Donaudampf") + 50.0;
    t.save_breaks(vec![6], w);
    assert_eq!(drawn(&t, &layout(&t, Some(w), None)), ["Donau-", "dampf"]);
}

/// An opening mark after a soft hyphen that draws nothing, or a closing one before it, still hangs.
#[test]
fn hidden_soft_hyphens_let_punctuation_hang() {
    if !have_fonts() {
        return;
    }
    for align in [TextAlignH::Left, TextAlignH::Right, TextAlignH::Center] {
        let at = |s: &str| {
            let mut t = wrapping(s);
            (t.align_h, t.hanging_punctuation) = (align, true);
            let l = layout(&t, Some(width("hello") + 0.5), None);
            (l.lines.len(), l.glyphs.iter().map(|g| (g.gid, g.x)).collect::<Vec<_>>())
        };
        assert_eq!(at("(hello)"), at("\u{AD}(hello)\u{AD}"), "{align:?}");
    }
}

/// However many soft hyphens stand before a style run, title case knows the word goes on.
#[test]
fn title_case_goes_on_after_many_soft_hyphens() {
    if !have_fonts() {
        return;
    }
    let gids = |soft: usize| {
        let mut t = wrapping(&format!("donau{}dampf", "\u{AD}".repeat(soft)));
        t.style.case = TextCase::Title;
        let mut style = t.style.clone();
        style.font_size = 20.0;
        t.runs.push(StyleRun { start: 5 + soft, end: 10 + soft, style });
        t.normalize();
        layout(&t, None, None).glyphs.iter().map(|g| g.gid).collect::<Vec<_>>()
    };
    assert_eq!(gids(0), gids(200));
}

/// Right to left, the hyphen is at the line's left end: the ellipsis replaces it there too, and the
/// letters close up.
#[test]
fn an_ellipsis_replaces_the_hyphen_right_to_left() {
    if !have_fonts() {
        return;
    }
    let mut t = wrapping("שלום\u{AD}עולםעולם");
    // Room for the hyphen and an ellipsis of any font.
    let w = hyphenated("שלום") + 24.0;
    let whole = layout(&t, Some(w), None);
    assert!(whole.lines[0].rtl && drawn(&t, &whole)[0].ends_with('-'), "{:?}", drawn(&t, &whole));
    t.auto_resize = TextAutoResize::Truncate;
    t.max_lines = 1;
    let l = layout(&t, Some(w), Some(500.0));
    assert!(l.truncated && l.lines.len() == 1);
    assert!(l.glyphs.iter().all(|g| g.char_start != 4 || g.char_end == g.char_start), "no hyphen beside the ellipsis");
    assert_eq!(l.glyphs.len(), 5, "four letters and the ellipsis");
    let left = l.glyphs.iter().map(|g| g.x).fold(f64::INFINITY, f64::min);
    assert!(left.abs() < 0.01, "the letters close up: {left}");
}

#[test]
fn aligned_and_styled_lines_hold_their_hyphen() {
    if !have_fonts() {
        return;
    }
    let w = hyphenated("schiff") + 6.0;
    for wrap_style in [WrapStyle::Auto, WrapStyle::Balance, WrapStyle::Pretty] {
        for (align, hanging) in [(TextAlignH::Right, false), (TextAlignH::Justified, false), (TextAlignH::Right, true)] {
            let mut t = wrapping(&format!("Die {SOFT}"));
            (t.align_h, t.hanging_punctuation, t.wrap_style) = (align, hanging, wrap_style);
            let mut style = t.style.clone();
            style.font_size = 20.0;
            t.runs.push(StyleRun { start: 6, end: 10, style });
            t.normalize();
            let l = layout(&t, Some(w), None);
            let hyphens = drawn(&t, &l).iter().filter(|s| s.ends_with('-')).count();
            assert!(hyphens >= 2, "{wrap_style:?} {align:?} {hanging}: {:?}", drawn(&t, &l));
            // Trailing spaces hang past the edge, as in any text.
            let chars: Vec<char> = t.characters.chars().collect();
            let end = |g: &Glyph| g.x + if hanging && chars[g.char_start] == '\u{AD}' { 0.0 } else { g.advance };
            let right = l.glyphs.iter().filter(|g| chars[g.char_start] != ' ').map(end).fold(0.0, f64::max);
            assert!(right <= w + 0.01, "{wrap_style:?} {align:?} {hanging}: {right} past {w}");
        }
    }
}

/// Only a word broken where nothing allows it is reported: not CJK text, not a URL after a slash, not a
/// word at its hyphen.
#[test]
fn allowed_breaks_split_no_word() {
    if !have_fonts() {
        return;
    }
    let url = "example/images/large/photos";
    for (s, w) in [
        ("中文文本可以在任何字符之间换行。", 60.0),
        ("日本語のテキストはキャットでも、ッャーも切れる。", 25.0),
        ("한국어 문장은 음절 사이에서 줄이 바뀝니다", 60.0),
        (url, width("example/images/") + 1.0),
        ("Nord-Ostsee-Kanal", width("Ostsee-") + 1.0),
        ("two short words", width("words") + 1.0),
    ] {
        let l = layout(&wrapping(s), Some(w), None);
        assert!(l.lines.len() > 1, "{s} wraps");
        assert!(l.lines.iter().all(|line| !line.splits_word), "{s}: {:?}", drawn(&wrapping(s), &l));
    }
}

#[test]
fn soft_hyphens_in_odd_places_lay_out() {
    if !have_fonts() {
        return;
    }
    let long = format!("a{}b", "\u{AD}".repeat(5_000));
    let ligatures = "f\u{AD}l".repeat(500);
    for s in ["\u{AD}", "\u{AD}\u{AD}\n\u{AD}", "a \u{AD}b", "-\u{AD}b", "אבג\u{AD}דהו", "a\u{AD}\u{301}b", "日\u{AD}本", &long, &ligatures] {
        for w in [None, Some(1.0), Some(30.0)] {
            let l = layout(&wrapping(s), w, None);
            assert_eq!(l.lines.last().unwrap().char_end, s.chars().count(), "{s:.20?} {w:?}");
        }
    }
    // After a space or a hyphen there is nothing to hyphenate.
    for s in ["wide \u{AD}word", "wide-\u{AD}word"] {
        let t = wrapping(s);
        let l = layout(&t, Some(width("wide-") + 1.0), None);
        let first = &drawn(&t, &l)[0];
        assert!(first == "wide" || first == "wide-", "{first}");
    }
}
