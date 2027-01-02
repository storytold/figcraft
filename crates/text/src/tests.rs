use super::*;
use figcraft_doc::{TextAlignH, TextData, TextDecoration};

fn have_fonts() -> bool {
    db().write().unwrap().default_face().is_some() || {
        scan_system_fonts();
        db().write().unwrap().default_face().is_some()
    }
}

#[test]
fn lays_out_single_line() {
    if !have_fonts() {
        eprintln!("no fonts; skipping");
        return;
    }
    let mut t = TextData::new("Hello");
    t.style.font_size = 20.0;
    let l = layout(&t, None, None);
    assert_eq!(l.lines.len(), 1);
    assert!(l.glyphs.len() >= 5);
    assert!(l.width > 30.0 && l.width < 100.0, "{}", l.width);
    assert!(l.height > 20.0 && l.height < 30.0, "{}", l.height);
    // Caret moves right.
    assert!(l.caret(3).0 > l.caret(1).0);
    assert_eq!(l.hit(-5.0, 5.0), 0);
    assert_eq!(l.hit(1000.0, 5.0), 5);
}

#[test]
fn newline_and_wrap() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("one two three four five six\nseven");
    t.auto_resize = figcraft_doc::TextAutoResize::Height;
    let l = layout(&t, Some(60.0), None);
    assert!(l.lines.len() >= 3, "{}", l.lines.len());
    assert!(l.lines.iter().all(|ln| ln.width <= 60.0 + 1e-6 || ln.glyph_end - ln.glyph_start <= 1));
    // Auto width ignores the box.
    t.auto_resize = figcraft_doc::TextAutoResize::WidthAndHeight;
    assert_eq!(layout(&t, Some(60.0), None).lines.len(), 2);
}

#[test]
fn alignment_and_decoration() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("Hi");
    t.auto_resize = figcraft_doc::TextAutoResize::None;
    t.align_h = TextAlignH::Right;
    t.style.decoration = TextDecoration::Underline;
    let l = layout(&t, Some(200.0), None);
    let last = l.glyphs.last().unwrap();
    assert!((last.x + last.advance - 200.0).abs() < 0.5);
    assert_eq!(l.decorations.len(), 1);
}

#[test]
fn empty_and_hostile_inputs() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("");
    let l = layout(&t, None, None);
    assert_eq!(l.lines.len(), 1);
    assert!(l.height > 0.0);
    t.characters = "\n\n".into();
    assert_eq!(layout(&t, None, None).lines.len(), 3);
    t.style.font_size = f64::NAN;
    t.characters = "x".into();
    let _ = layout(&t, Some(f64::NAN), Some(-1.0));
    t.runs.push(figcraft_doc::StyleRun { start: 5, end: 2, style: Default::default() });
    let _ = layout(&t, None, None);
    let mut emoji = TextData::new("a😀b 漢字 ß");
    emoji.style.case = figcraft_doc::TextCase::Upper;
    let l = layout(&emoji, None, None);
    assert!(!l.glyphs.is_empty());
}

#[test]
fn truncate() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("a very long line of text that will not fit at all");
    t.auto_resize = figcraft_doc::TextAutoResize::Truncate;
    let l = layout(&t, Some(80.0), Some(16.0));
    assert!(l.truncated);
    assert_eq!(l.lines.len(), 1);
}

#[test]
fn glyph_paths_have_area() {
    if !have_fonts() {
        return;
    }
    use figcraft_geom::Shape;
    let t = TextData::new("O");
    let l = layout(&t, None, None);
    let p = l.to_path();
    assert!(p.area().abs() > 1.0);
}

fn inter() -> Option<std::sync::Arc<Face>> {
    if !have_fonts() {
        return None;
    }
    db().write().unwrap().find("Inter", "Regular").filter(|f| f.family == "Inter")
}

#[test]
fn opentype_features_change_shaping() {
    let Some(face) = inter() else {
        eprintln!("Inter not embedded; skipping");
        return;
    };
    let mut t = TextData::new("1111 0");
    t.style.font_size = 20.0;
    let base = layout(&t, None, None);
    if face.has_feature(b"tnum") {
        t.features.insert("tnum".into(), true);
        let tab = layout(&t, None, None);
        assert!((tab.width - base.width).abs() > 0.01, "tnum should change digit widths");
        t.features.clear();
    }
    if face.has_feature(b"zero") {
        t.features.insert("zero".into(), true);
        let z = layout(&t, None, None);
        let zero_gid = |l: &TextLayout| l.glyphs.iter().find(|g| g.char_start == 5).map(|g| g.gid);
        assert_ne!(zero_gid(&z), zero_gid(&base), "zero should pick the slashed zero");
    }
    // Invalid tags are ignored, never a crash.
    t.features.insert("bogus-tag".into(), true);
    t.features.insert("".into(), false);
    let _ = layout(&t, None, None);
}

/// `text` laid out in the synthetic font `family` with OpenType `features` set.
fn shaped(family: &str, text: &str, features: &[(&str, bool)]) -> TextLayout {
    let mut t = TextData::new(text);
    t.style.font_family = family.into();
    t.features.extend(features.iter().map(|(tag, on)| ((*tag).to_owned(), *on)));
    layout(&t, None, None)
}

fn gids(l: &TextLayout) -> Vec<u32> {
    l.glyphs.iter().map(|g| g.gid).collect()
}

/// Whether the synthetic font `family` is the face found for it and has `tag`.
fn has(family: &str, tag: &[u8; 4]) -> Option<bool> {
    find_face(family, "Regular").filter(|f| f.family == family).map(|f| f.has_feature(tag))
}

#[test]
fn kerning_is_detected_in_gpos_and_switches_off() {
    use crate::fontdb::fallback_tests::{kern_pair, synthetic_font_with};
    let (kerned, plain) = ("Features Kerned", "Features Unkerned");
    load_font_bytes(synthetic_font_with(kerned, 500, &[], &[(b"kern", kern_pair('A', 'V', -200))]));
    load_font_bytes(synthetic_font_with(plain, 500, &[], &[]));
    // Type settings lists Kerning only where it is detected.
    assert_eq!(has(kerned, b"kern"), Some(true));
    assert_eq!(has(plain, b"kern"), Some(false));
    let on = shaped(kerned, "AVAV", &[]).width;
    assert!(shaped(kerned, "AVAV", &[("kern", false)]).width > on, "switching kerning off spreads AV apart");
    assert_eq!(shaped(plain, "AVAV", &[]).width, shaped(plain, "AVAV", &[("kern", false)]).width);
}

#[test]
fn old_style_figures_are_found_and_drawn_only_in_a_font_that_has_them() {
    use crate::fontdb::fallback_tests::{single_subst, synthetic_font_with};
    let (with, without) = ("Figures Old Style", "Figures Lining Only");
    load_font_bytes(synthetic_font_with(with, 500, &[(b"onum", single_subst('0'..='9', 49))], &[]));
    load_font_bytes(synthetic_font_with(without, 500, &[], &[]));
    assert_eq!(has(with, b"onum"), Some(true));
    assert_eq!(has(without, b"onum"), Some(false));
    let digits = |family: &str, onum: bool| gids(&shaped(family, "2026", &[("onum", onum)]));
    assert_ne!(digits(with, true), digits(with, false), "old-style figures change the digits");
    assert_eq!(digits(without, true), digits(without, false), "a font without them draws the same digits");
}

#[test]
fn all_small_caps_turns_both_cases_and_switches_back() {
    use crate::fontdb::fallback_tests::{single_subst, synthetic_font_with};
    let family = "Features Small Caps";
    let gsub = [(b"smcp", single_subst('a'..='z', -64)), (b"c2sc", single_subst('A'..='Z', 32))];
    load_font_bytes(synthetic_font_with(family, 500, &gsub, &[]));
    let plain = gids(&shaped(family, "Ab", &[]));
    // The two tags Type settings' All small caps sets together.
    let all = gids(&shaped(family, "Ab", &[("smcp", true), ("c2sc", true)]));
    assert!(plain.iter().zip(&all).all(|(p, a)| p != a), "both letters change: {plain:?} {all:?}");
    assert_eq!(gids(&shaped(family, "Ab", &[("smcp", false), ("c2sc", false)])), plain, "off draws the letters as before");
}

#[test]
fn small_caps_native_or_synthesised() {
    let Some(face) = inter() else { return };
    let mut t = TextData::new("Ab");
    t.style.font_size = 20.0;
    let orig = layout(&t, None, None);
    t.style.case = figcraft_doc::TextCase::SmallCaps;
    let sc = layout(&t, None, None);
    let b = |l: &TextLayout| l.glyphs.iter().find(|g| g.char_start == 1).cloned().unwrap();
    let (ob, sb) = (b(&orig), b(&sc));
    assert_ne!(ob.gid, sb.gid, "the lower-case b becomes a small capital");
    if !face.has_feature(b"smcp") {
        // Synthesised: a capital B drawn smaller than the A.
        assert_eq!(sb.gid, face.glyph_for('B'));
        assert!(sb.size < 20.0);
    }
    // Upper-case letters are untouched.
    assert_eq!(sc.glyphs.iter().find(|g| g.char_start == 0).unwrap().gid, face.glyph_for('A'));
}

#[test]
fn superscript_native_or_synthesised_and_never_mixed() {
    // "Figma tries to use any superscript/subscript glyphs provided by the font. If it isn't
    // provided, Figma draws a synthesized version by using the font's standard version of the
    // character, shrinking it, and positioning it accordingly." and a layer mixing both "will all
    // update to the synthesized form for consistency" (Explore text properties).
    let Some(face) = inter() else { return };
    let mut t = TextData::new("x2");
    t.style.font_size = 20.0;
    let plain = layout(&t, None, None);
    t.features.insert("sups".into(), true);
    let sup = layout(&t, None, None);
    let at = |l: &TextLayout, i: usize| l.glyphs.iter().find(|g| g.char_start == i).cloned().unwrap();
    let native = |i: usize| at(&sup, i).gid != at(&plain, i).gid && (at(&sup, i).size - 20.0).abs() < 1e-9;
    let synthesised = |i: usize| at(&sup, i).gid == at(&plain, i).gid && at(&sup, i).size < 20.0 && at(&sup, i).y < at(&plain, i).y;
    assert!((native(0) && native(1)) || (synthesised(0) && synthesised(1)), "both glyphs the same way: {:?} {:?}", at(&sup, 0), at(&sup, 1));
    if !face.has_feature(b"sups") {
        assert!(synthesised(0) && synthesised(1), "no sups in the face: synthesised");
    }
    t.features.insert("sups".into(), false);
    t.features.insert("subs".into(), true);
    let sub = layout(&t, None, None);
    let g = at(&sub, 1);
    let p = at(&plain, 1);
    assert!((g.gid != p.gid && (g.size - 20.0).abs() < 1e-9) || (g.size < 20.0 && g.y > p.y), "subscript: native, or shrunk and lowered: {g:?}");
    // Capitalised, the same holds: the check against the face's own glyphs sees the characters
    // shaping saw (an X, not an x), so a face with a superscript 2 and no superscript X
    // synthesises both rather than mixing them.
    t.features.clear();
    t.style.case = figcraft_doc::TextCase::Upper;
    let plain_up = layout(&t, None, None);
    t.features.insert("sups".into(), true);
    let up = layout(&t, None, None);
    let native_up = |i: usize| at(&up, i).gid != at(&plain_up, i).gid && (at(&up, i).size - 20.0).abs() < 1e-9;
    let synth_up = |i: usize| at(&up, i).gid == at(&plain_up, i).gid && at(&up, i).size < 20.0 && at(&up, i).y < at(&plain_up, i).y;
    assert!(
        (native_up(0) && native_up(1)) || (synth_up(0) && synth_up(1)),
        "upper case: both glyphs the same way: {:?} {:?}",
        at(&up, 0),
        at(&up, 1)
    );
}

#[test]
fn title_case_across_runs() {
    if inter().is_none() {
        return;
    }
    let mut t = TextData::new("hello world");
    t.style.case = figcraft_doc::TextCase::Title;
    // "hel" bold, "lo world" regular: the word continues across the run boundary.
    t.restyle(0, 3, |s| s.font_style = "Bold".into());
    let l = layout(&t, None, None);
    assert!(drawn_as(&l, 3, 'l'), "mid-word char after a run boundary stays lower-case");
    assert!(drawn_as(&l, 6, 'W'));
}

/// The glyph laid out for char `i` is `c` in its own face (an installed Inter of another version
/// than the built-in one numbers its glyphs differently, and may draw only some styles).
fn drawn_as(l: &TextLayout, i: usize, c: char) -> bool {
    l.glyphs.iter().find(|g| g.char_start == i).is_some_and(|g| g.gid == g.face.glyph_for(c))
}

#[test]
fn title_case_after_opening_apostrophe_on_canvas() {
    if inter().is_none() {
        return;
    }
    let expect = |s: &str, want: &str| {
        for split in [None, Some(1), Some(2)] {
            let mut t = TextData::new(s);
            t.style.case = figcraft_doc::TextCase::Title;
            if let Some(n) = split {
                t.restyle(0, n, |st| st.font_style = "Bold".into());
            }
            let l = layout(&t, None, None);
            assert!(want.chars().enumerate().all(|(i, c)| drawn_as(&l, i, c)), "{s:?} split {split:?}");
        }
    };
    expect("'hello world'", "'Hello World'");
    expect("say 'hi'", "Say 'Hi'");
    expect("don't", "Don't");
    expect("\u{2019}hello", "\u{2019}Hello");
}

#[test]
fn lists_hang_and_number() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("one two three four five six seven\nb");
    t.auto_resize = figcraft_doc::TextAutoResize::Height;
    t.list = figcraft_doc::ListStyle::Bulleted;
    t.paragraph_indent = 30.0;
    let l = layout(&t, Some(90.0), None);
    assert!(l.lines.len() >= 3);
    let first_text = |li: usize| {
        let ln = &l.lines[li];
        l.glyphs[ln.glyph_start..ln.glyph_end].iter().find(|g| g.char_end > g.char_start).map(|g| g.x).unwrap()
    };
    // Wrapped lines hang at the same x as the first line's text (paragraph indent is ignored in lists).
    assert!((first_text(0) - first_text(1)).abs() < 0.01);
    assert!(first_text(0) > 0.0);
    // The bullet sits left of the text, and carets never land on it.
    let ln = &l.lines[0];
    let marker = l.glyphs[ln.glyph_start..ln.glyph_end].iter().find(|g| g.char_end == g.char_start).unwrap();
    assert!(marker.x < first_text(0));
    assert!(l.caret(0).0 >= first_text(0) - 0.01);

    // Numbered: ten paragraphs, the text column clears "10.".
    let mut n = TextData::new((1..=10).map(|i| format!("p{i}")).collect::<Vec<_>>().join("\n"));
    n.list = figcraft_doc::ListStyle::Numbered;
    let l = layout(&n, None, None);
    assert_eq!(l.lines.len(), 10);
    let last = &l.lines[9];
    let gl = &l.glyphs[last.glyph_start..last.glyph_end];
    let marker_end = gl.iter().filter(|g| g.char_end == g.char_start).map(|g| g.x + g.advance).fold(0.0, f64::max);
    let text_x = gl.iter().find(|g| g.char_end > g.char_start).unwrap().x;
    assert!(marker_end < text_x, "{marker_end} < {text_x}");
}

#[test]
fn paragraph_indent_first_line_only() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("aaa bbb ccc ddd eee fff ggg");
    t.auto_resize = figcraft_doc::TextAutoResize::Height;
    t.paragraph_indent = 20.0;
    let l = layout(&t, Some(70.0), None);
    assert!(l.lines.len() >= 2);
    let x0 = |li: usize| l.glyphs[l.lines[li].glyph_start].x;
    assert!((x0(0) - 20.0).abs() < 0.5, "{}", x0(0));
    assert!(x0(1) < 1.0);
}

#[test]
fn truncate_max_lines_with_ellipsis() {
    let Some(face) = inter() else { return };
    let mut t = TextData::new("first line\nsecond line\nthird line");
    t.auto_resize = figcraft_doc::TextAutoResize::Truncate;
    t.max_lines = 2;
    let l = layout(&t, Some(300.0), Some(1000.0));
    assert!(l.truncated);
    assert_eq!(l.lines.len(), 2);
    let last = l.glyphs.last().unwrap();
    assert_eq!(last.gid, face.glyph_for('…'));
    // Auto height truncates at max_lines too; a fixed box shows every line.
    t.auto_resize = figcraft_doc::TextAutoResize::Height;
    assert_eq!(layout(&t, Some(300.0), None).lines.len(), 2);
    t.auto_resize = figcraft_doc::TextAutoResize::None;
    assert_eq!(layout(&t, Some(300.0), Some(1000.0)).lines.len(), 3);
}

#[test]
fn vertical_alignment_in_fixed_box() {
    if !have_fonts() {
        return;
    }
    let mut t = TextData::new("Hi");
    t.auto_resize = figcraft_doc::TextAutoResize::None;
    t.align_v = figcraft_doc::TextAlignV::Bottom;
    let mut n = figcraft_doc::Node::new(figcraft_doc::NodeId(1), figcraft_doc::NodeKind::Text(t.clone().into()), "t", 100.0, 100.0);
    let (l, dy) = layout_node(&n).unwrap();
    assert!((dy + l.height - 100.0).abs() < 1e-6);
    t.align_v = figcraft_doc::TextAlignV::Middle;
    n.kind = figcraft_doc::NodeKind::Text(t.clone().into());
    let (l, dy) = layout_node(&n).unwrap();
    assert!((dy - (100.0 - l.height) / 2.0).abs() < 1e-6);
    // Auto height ignores vertical alignment.
    t.auto_resize = figcraft_doc::TextAutoResize::Height;
    n.kind = figcraft_doc::NodeKind::Text(t.into());
    assert_eq!(layout_node(&n).unwrap().1, 0.0);
}

/// A variable font with a usable weight axis, if one is installed (craft-fonts or the system).
fn variable_face() -> Option<std::sync::Arc<Face>> {
    if !have_fonts() {
        return None;
    }
    scan_system_fonts();
    ["Inter", "Bahnschrift", "Segoe UI Variable", "Roboto Flex", "Noto Sans", "Cantarell", "Source Sans 3", "Open Sans", "Roboto"]
        .into_iter()
        .filter_map(|fam| find_face(fam, "Regular").filter(|f| f.family.eq_ignore_ascii_case(fam)))
        .find(|f| f.axis("wght").is_some_and(|a| a.max - a.min >= 200.0))
}

#[test]
fn variable_font_axes_change_shaping_and_outlines() {
    let Some(face) = variable_face() else {
        eprintln!("no variable font installed; skipping");
        return;
    };
    let wght = face.axis("wght").cloned().unwrap();
    let wi = face.axes.iter().position(|a| a.tag == "wght").unwrap();
    let mut t = TextData::new("Hamburgefonts");
    t.style.font_family = face.family.clone();
    t.style.font_style = face.style.clone();
    t.style.font_size = 40.0;
    t.style.variations.insert("wght".into(), wght.min);
    let light = layout(&t, None, None);
    t.style.variations.insert("wght".into(), wght.max);
    let heavy = layout(&t, None, None);
    assert!(heavy.glyphs.iter().filter(|g| g.face.id == face.id).all(|g| !g.coords.is_empty()), "glyphs carry the instance");
    let first = |l: &TextLayout| l.glyphs.first().map(|g| g.path().elements().to_vec());
    assert_ne!(first(&light), first(&heavy), "the weight axis changes the outlines");
    assert!(heavy.width >= light.width, "heavier is not narrower: {} < {}", heavy.width, light.width);
    // Values clamp to the axis; unknown axes and junk are ignored.
    t.style.variations.insert("wght".into(), 1e9);
    t.style.variations.insert("ZZZZ".into(), 5.0);
    t.style.variations.insert("wdth".into(), f64::NAN);
    let v = face.axis_values(&t.style);
    assert_eq!(v.len(), face.axes.len());
    assert_eq!(v.get(wi).copied(), Some(wght.max));
    assert!(v.iter().all(|x| x.is_finite()));
    let _ = layout(&t, None, None);
    // Without custom values, the style name implies the weight (or picks the named instance).
    t.style.variations.clear();
    t.style.font_style = "Bold".into();
    let v = face.axis_values(&t.style);
    let want = face.instance("Bold").and_then(|i| i.coords.get(wi).copied()).unwrap_or_else(|| wght.clamp(700.0));
    assert_eq!(v.get(wi).copied(), Some(want));
    // Named instances are offered as styles.
    if face.instances.len() > 1 {
        assert!(family_styles(&face.family).len() >= 2);
    }
    // The default instance needs no coordinates.
    assert!(face.coords(&face.axes.iter().map(|a| a.default).collect::<Vec<_>>()).is_empty());
}

#[test]
fn static_fonts_have_no_axes() {
    if !have_fonts() {
        return;
    }
    let Some(face) = db().write().unwrap().default_face() else { return };
    if face.is_variable() {
        return;
    }
    let mut st = figcraft_doc::TextStyle::default();
    st.variations.insert("wght".into(), 900.0);
    assert!(face.axis_values(&st).is_empty());
    assert!(face.coords(&[700.0]).is_empty());
}

#[test]
fn bidi_visual_order_follows_levels() {
    assert_eq!(crate::layout::visual_order(&[0, 0, 1, 1, 1, 0]), vec![0, 1, 4, 3, 2, 5]);
    // A left-to-right run inside a right-to-left paragraph keeps its order.
    assert_eq!(crate::layout::visual_order(&[1, 1, 2, 2, 1]), vec![4, 2, 3, 1, 0]);
    assert_eq!(crate::layout::visual_order(&[0, 0, 0]), vec![0, 1, 2]);
    assert!(crate::layout::visual_order(&[]).is_empty());
    // Plain left-to-right text skips the analysis.
    assert!(crate::layout::Bidi::of("Hello, world 123", &[]).is_none());
    assert!(crate::layout::Bidi::of("Hello, world 123", &[None, None]).is_none());
    let b = crate::layout::Bidi::of("abc \u{5D0}\u{5D1}\u{5D2}\n\u{5D3} x", &[]).unwrap();
    assert_eq!(b.levels.get(..4), Some(&[0, 0, 0, 0][..]));
    assert!(b.levels.get(4..7).unwrap().iter().all(|l| l % 2 == 1));
    // Paragraph direction comes from each paragraph's first strong char.
    assert!(!b.rtl_para[0] && b.rtl_para[8]);
}

/// A paragraph's forced base direction (Text ▸ Text direction, #1830): the base level is given,
/// the letters' own levels still follow the rules, and the other paragraphs keep theirs.
#[test]
fn forced_direction_sets_a_paragraphs_base_level() {
    use crate::layout::Bidi;
    // Latin letters forced right to left: an embedded left-to-right run (level 2) in a
    // right-to-left paragraph; the next paragraph, unforced, stays left to right.
    let b = Bidi::of("ab\ncd", &[Some(true), None]).unwrap();
    assert_eq!(b.rtl_para, [true, true, true, false, false, false], "and the position after the last char");
    assert_eq!((b.levels.get(..2), b.levels.get(3..)), (Some(&[2, 2][..]), Some(&[0, 0][..])));
    // Hebrew forced left to right: a right-to-left run (level 1) in a left-to-right paragraph.
    let b = Bidi::of("\u{5D0}\u{5D1}", &[Some(false)]).unwrap();
    assert_eq!(b.rtl_para, [false, false, false]);
    assert_eq!(b.levels, [1, 1]);
    // Forcing what the letters already say changes nothing; a paragraph past the forced list is
    // detected.
    let b = Bidi::of("\u{5D0}\n\u{5D1}", &[Some(true)]).unwrap();
    assert_eq!(b.rtl_para, [true, true, true, true]);
    assert_eq!((b.levels.first(), b.levels.last()), (Some(&1), Some(&1)));
    // The empty paragraph after a final newline has its own direction: forced, else left to right.
    let b = Bidi::of("ab\n", &[None, Some(true)]).unwrap();
    assert_eq!(b.rtl_para, [false, false, false, true]);
    let b = Bidi::of("\u{5D0}\n", &[]).unwrap();
    assert_eq!(b.rtl_para, [true, true, false]);
    assert_eq!(Bidi::of("", &[Some(true)]).map(|b| b.rtl_para), Some(vec![true]));
}

/// The x of the glyph for char `i`.
fn glyph_x(l: &TextLayout, i: usize) -> f64 {
    l.glyphs.iter().find(|g| g.char_start == i && g.char_end > i).map(|g| g.x).unwrap()
}

#[test]
fn bidi_runs_lay_out_right_to_left() {
    if !have_fonts() {
        eprintln!("no fonts; skipping");
        return;
    }
    // Hebrew inside an English line: its first letter is right of its last.
    let mut t = TextData::new("abc \u{5D0}\u{5D1}\u{5D2}");
    t.style.font_size = 20.0;
    let l = layout(&t, None, None);
    assert!(!l.lines[0].rtl);
    assert!(glyph_x(&l, 2) < glyph_x(&l, 6), "Hebrew after the English");
    assert!(glyph_x(&l, 4) > glyph_x(&l, 6), "א right of ג");
    assert!(l.glyphs.iter().filter(|g| g.char_start >= 4).all(|g| g.rtl));
    // Glyphs are stored left to right and don't overlap.
    let xs: Vec<f64> = l.glyphs.iter().map(|g| g.x).collect();
    assert!(xs.windows(2).all(|w| w[0] <= w[1] + 1e-6), "{xs:?}");

    // A Hebrew paragraph with English inside: English sits on the left, in reading order.
    let t = TextData::new("\u{5D0}\u{5D1}\u{5D2} abc");
    let l = layout(&t, None, None);
    assert!(l.lines[0].rtl);
    assert!(glyph_x(&l, 4) < glyph_x(&l, 5) && glyph_x(&l, 6) < glyph_x(&l, 2));
    assert!(glyph_x(&l, 0) > glyph_x(&l, 2));
    // The caret starts at the right and ends at the left; clicks map back.
    let right = l.glyphs.iter().map(|g| g.x + g.advance).fold(0.0, f64::max);
    assert!((l.caret(0).0 - right).abs() < 1e-6, "{} vs {right}", l.caret(0).0);
    assert!(l.caret(7).0 < glyph_x(&l, 2));
    assert_eq!(l.hit(right + 50.0, 5.0), 0);
    assert_eq!(l.hit(-50.0, 5.0), 4, "left of the English run: before 'a'");
    // Selecting the Hebrew word highlights its glyphs only.
    let r = l.selection_rects(0, 3);
    assert_eq!(r.len(), 1);
    assert!(r[0].x0 >= glyph_x(&l, 2) - 1e-6 && r[0].x1 <= right + 1e-6 && r[0].x0 > glyph_x(&l, 6));
}

#[test]
fn arrows_move_visually_through_right_to_left_runs() {
    if !have_fonts() {
        eprintln!("no fonts; skipping");
        return;
    }
    for text in ["abc \u{5D0}\u{5D1}\u{5D2} def", "\u{5D0}\u{5D1}\u{5D2} abc \u{5D3}\u{5D4}"] {
        let l = layout(&TextData::new(text), None, None);
        let n = text.chars().count();
        // Start at the visual left edge and step right until the caret stops moving right.
        let mut i = (0..=n).min_by(|a, b| l.caret(*a).0.total_cmp(&l.caret(*b).0)).unwrap();
        let mut xs = vec![l.caret(i).0];
        let mut seen = vec![i];
        for _ in 0..(2 * n) {
            let Some(j) = l.visual_step(i, true) else { panic!("bidi line steps visually") };
            if j > n || l.caret(j.min(n)).0 <= *xs.last().unwrap() {
                break;
            }
            i = j;
            xs.push(l.caret(i).0);
            seen.push(i);
        }
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{text}: {xs:?}");
        assert!(seen.len() >= n - 1, "{text}: visited {seen:?}");
        // And back.
        let back = l.visual_step(i, false).unwrap();
        assert!(l.caret(back).0 < l.caret(i).0);
    }
    // Plain left-to-right lines step by char (the caller's default).
    assert!(layout(&TextData::new("plain"), None, None).visual_step(1, true).is_none());
}

#[test]
fn visual_steps_use_the_first_owner_of_a_wrapped_cluster() {
    use crate::fontdb::fallback_tests::synthetic_font_with;
    use crate::layout::{CARET_EDGES, CARET_POSITIONS};
    let family = "Caret Cluster Test";
    load_font_bytes(synthetic_font_with(family, 500, &[], &[]));
    let mut l = shaped(family, "A", &[]);
    let a = Glyph { char_start: 0, char_end: 4, x: 10.0, advance: 40.0, rtl: true, ..l.glyphs[0].clone() };
    let b = Glyph { char_start: 2, char_end: 6, x: 100.0, ..a.clone() };
    l.glyphs = vec![a, b.clone(), Glyph { x: 150.0, ..b }];
    let first = Line { char_start: 0, char_end: 4, glyph_start: 0, glyph_end: 1, rtl: true, ..l.lines[0].clone() };
    l.lines = vec![first.clone(), Line { char_start: 2, char_end: 8, glyph_start: 1, glyph_end: 3, x: 100.0, width: 90.0, ..first }];
    assert_eq!(l.caret(2), (30.0, 0));
    assert_eq!(l.caret(4), (120.0, 1));
    assert_eq!(l.caret(6), (100.0, 1));
    for (index, right, next, edges) in [(4, true, 3, 2), (5, false, 6, 2), (6, false, 2, 3), (6, true, 5, 3)] {
        CARET_POSITIONS.set(0);
        CARET_EDGES.set(0);
        assert_eq!(l.visual_step(index, right), Some(next));
        assert_eq!(CARET_POSITIONS.get(), 4);
        assert_eq!(CARET_EDGES.get(), edges);
    }
}

#[test]
fn visual_steps_treat_hidden_soft_hyphens_like_the_caret() {
    use crate::fontdb::fallback_tests::synthetic_font_with;
    let family = "Caret Gap Test";
    load_font_bytes(synthetic_font_with(family, 500, &[], &[]));
    let mut l = shaped(family, "A", &[]);
    let first = Glyph { char_start: 0, char_end: 1, x: 20.0, advance: 10.0, rtl: true, ..l.glyphs[0].clone() };
    let last = Glyph { char_start: 2, char_end: 3, x: 0.0, ..first.clone() };
    // Glyphs in visual order: no glyph occupies the hidden soft hyphen at index 1.
    l.glyphs = vec![last, first];
    l.lines = vec![Line { char_start: 0, char_end: 3, glyph_start: 0, glyph_end: 2, rtl: true, x: 0.0, width: 30.0, ..l.lines[0].clone() }];
    assert_eq!((0..=3).map(|i| l.caret(i).0).collect::<Vec<_>>(), [30.0, 10.0, 10.0, 0.0]);
    // At equal screen positions the earliest logical index wins.
    assert_eq!(l.visual_step(0, false), Some(1));
    assert_eq!(l.visual_step(3, true), Some(1));
    for index in 0..=3 {
        let x = l.caret(index).0;
        for right in [false, true] {
            let want = (0..=3)
                .filter(|i| *i != index)
                .map(|i| (i, l.caret(i).0))
                .filter(|(_, cx)| if right { *cx > x + 0.01 } else { *cx < x - 0.01 })
                .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()).then(a.0.cmp(&b.0)))
                .map(|(i, _)| i)
                .unwrap_or(if right { index.saturating_sub(1) } else { index + 1 });
            assert_eq!(l.visual_step(index, right), Some(want), "{index}, right={right}");
        }
    }
}

#[test]
fn selection_through_text_end_stays_inside_auto_width_box() {
    if !have_fonts() {
        return;
    }
    for size in [12.0, 24.0, 96.0] {
        let mut t = TextData::new("Hello world");
        t.style.font_size = size;
        let l = layout(&t, None, None);
        let n = "Hello world".chars().count();
        let right = l.selection_rects(0, n).last().map_or(f64::NAN, |r| r.x1);
        assert!(right <= l.width.ceil(), "size {size}: right {right} > ceil(width) {}", l.width.ceil());
    }
    // A selected paragraph break still shows past the end of its line.
    let t = TextData::new("Hello\nworld");
    let l = layout(&t, None, None);
    let r = l.selection_rects(0, 6);
    let first = r.first().map_or(f64::NAN, |r| r.x1);
    assert!(first > l.caret(5).0 + 1.0, "{first}");
}

/// The selection rect drawn on line `li` of `l`, if any.
fn rect_on(l: &TextLayout, rects: &[figcraft_geom::Rect], li: usize) -> Option<figcraft_geom::Rect> {
    let top = l.lines.get(li)?.top;
    rects.iter().find(|r| (r.y0 - top).abs() < 1e-6).copied()
}

#[test]
fn select_all_highlights_an_empty_last_line() {
    if !have_fonts() {
        return;
    }
    // "Hello\n": the trailing break leaves an empty second line (#665).
    let l = layout(&TextData::new("Hello\n"), None, None);
    assert_eq!(l.lines.len(), 2);
    let Some(r) = rect_on(&l, &l.selection_rects(0, 6), 1) else { panic!("no highlight on the empty last line") };
    // A paragraph-break mark at the line's start, not at the end of "Hello" above.
    assert!(r.x0.abs() < 1e-6 && (r.width() - 4.0).abs() < 1e-6, "{r:?}");
    assert!(rect_on(&l, &l.selection_rects(5, 6), 1).is_some());
    // Selecting part of the first line, or a caret, leaves the empty line alone.
    assert!(l.selection_rects(0, 1).iter().all(|r| r.y0 < l.lines[1].top - 1e-6), "{:?}", l.selection_rects(0, 1));
    assert!(l.selection_rects(6, 6).is_empty());
    // A right-to-left paragraph marks its empty last line too.
    let rtl = layout(&TextData::new("\u{5E9}\u{5DC}\u{5D5}\u{5DD}\n"), None, None);
    let Some(r) = rect_on(&rtl, &rtl.selection_rects(0, 5), 1) else { panic!("no highlight on the empty right-to-left line") };
    assert!(r.x0.abs() < 1e-6 && (r.width() - 4.0).abs() < 1e-6, "{r:?}");
}

#[test]
fn selection_after_a_line_break_starts_at_the_line_start() {
    if !have_fonts() {
        return;
    }
    // Not at the end of the line above, where `caret` puts the index after the break.
    let l = layout(&TextData::new("Hello\nworld"), None, None);
    let Some(r) = rect_on(&l, &l.selection_rects(0, 11), 1) else { panic!("no highlight on the second line") };
    assert!(r.x0.abs() < 1e-6 && r.x1 > l.caret(10).0, "{r:?}");
    // An empty line in the middle shows its break mark at its start.
    let m = layout(&TextData::new("Hello\n\nworld"), None, None);
    let Some(r) = rect_on(&m, &m.selection_rects(0, 12), 1) else { panic!("no highlight on the empty line") };
    assert!(r.x0.abs() < 1e-6 && (r.width() - 4.0).abs() < 1e-6, "{r:?}");
    // A break followed by text still doesn't highlight the next line's start.
    assert!(rect_on(&l, &l.selection_rects(0, 6), 1).is_none());
}

#[test]
fn the_caret_after_a_line_break_sits_on_the_next_line() {
    if !have_fonts() {
        return;
    }
    // Before the break: the end of its line; after it: the start of the next (after Enter, the
    // caret shows on the new line, and Up/Down count from there).
    let l = layout(&TextData::new("ab\ncd"), None, None);
    assert_eq!(l.caret(2).1, 0);
    assert!(l.caret(2).0 > 0.0);
    assert_eq!(l.caret(3), (0.0, 1));
    // A trailing break: the caret sits on the empty last line.
    let l = layout(&TextData::new("ab\n"), None, None);
    assert_eq!(l.caret(3), (0.0, 1));
}

#[test]
fn lower_case_writes_final_sigma() {
    if !have_fonts() {
        return;
    }
    let gids = |t: &TextData| layout(t, None, None).glyphs.iter().map(|g| (g.gid, g.char_start)).collect::<Vec<_>>();
    let want = gids(&TextData::new("οδος ας"));
    let Some(face) = layout(&TextData::new("ς"), None, None).glyphs.first().map(|g| g.face.clone()) else { return };
    if face.glyph_for('σ') == face.glyph_for('ς') {
        eprintln!("face has no distinct final sigma; skipping");
        return;
    }
    let mut t = TextData::new("ΟΔΟΣ ΑΣ");
    t.style.case = figcraft_doc::TextCase::Lower;
    assert_eq!(gids(&t), want, "one run");
    // The word split across two styled runs: the final form is still chosen from the whole text.
    let mut other = t.style.clone();
    other.font_size += 4.0;
    t.runs.push(figcraft_doc::StyleRun { start: 3, end: 4, style: other });
    assert_eq!(gids(&t).iter().map(|g| g.0).collect::<Vec<_>>(), want.iter().map(|g| g.0).collect::<Vec<_>>(), "split runs");
}

/// Chinese is written without spaces: justified, the room goes between its characters (each a word
/// of its own, as for line breaking), so the last one reaches the right edge too, and none opens
/// where a line couldn't break (before a closing mark, after an opening one). "Justify aligns the
/// first word in each line of text to the left-most edge, and the last to the right-most edge."
#[test]
fn justified_ideographs_spread_the_room_between_characters() {
    if !have_fonts() {
        return;
    }
    let lay_out = |s: &str, align, w| {
        let mut t = TextData::new(s);
        t.style.font_size = 20.0;
        t.align_h = align;
        t.auto_resize = figcraft_doc::TextAutoResize::Height;
        layout(&t, w, None)
    };
    // Box width cut inside char `fit`, so the first line is chars 0..fit; how many gaps lie before
    // each of its chars.
    let rows: [(&str, usize, &[i32], &str); 6] = [
        ("一二三四五六七八九十", 6, &[0, 1, 2, 3, 4, 5], "one gap between each pair of ideographs"),
        ("一二三。四五六七八九", 6, &[0, 1, 2, 2, 3, 4], "none before the full stop, which never starts a line"),
        ("一二三「四五六七八九", 6, &[0, 1, 2, 3, 3, 4], "none after the opening bracket, which never ends a line"),
        ("一二三\u{20DD}四五六七八九", 6, &[0, 1, 2, 2, 3, 4], "none inside a grapheme cluster: a combining mark stays on its base"),
        ("漢אב字一二三", 4, &[0, 1, 1, 2], "beside a right-to-left word (laid out ב then א), not inside it"),
        (
            "漢\u{202B}אב字一גד\u{202C}文一二三",
            10,
            &[0, 1, 4, 4, 2, 3, 1, 1, 1, 5],
            "beside a Chinese word embedded in a Hebrew phrase embedded in Chinese (laid out 漢 ד ג 字 一 ב א 文, the embedding marks of no width), and beside the phrase",
        ),
    ];
    for (s, fit, gaps_before, why) in rows {
        let natural = lay_out(s, TextAlignH::Left, None);
        let (fits, next) = (natural.caret(fit).0, natural.caret(fit + 1).0);
        assert!(next > fits, "{why}: chars need advances");
        let w = fits + (next - fits) / 4.0;
        let left = lay_out(s, TextAlignH::Left, Some(w));
        let just = lay_out(s, TextAlignH::Justified, Some(w));
        assert!(just.lines.len() >= 2 && just.lines[0].char_end == fit, "{why}: {:?}", just.lines);
        let extra = (w - left.lines[0].width) / f64::from(gaps_before[fit - 1]);
        assert_eq!(left.lines[0].char_end, fit, "{why}: {:?}", left.lines);
        assert!(extra > 0.0, "{why}");
        assert_eq!(left.glyphs.len(), just.glyphs.len());
        for (l, j) in left.glyphs.iter().zip(&just.glyphs).filter(|(g, _)| g.char_end <= fit) {
            let want = f64::from(gaps_before[l.char_start]) * extra;
            assert!((j.x - l.x - want).abs() < 1e-6, "{why}: char {} moved {} (want {want})", l.char_start, j.x - l.x);
        }
        let last = just.glyphs.iter().rfind(|g| g.char_end <= fit).unwrap();
        assert!((last.x + last.advance - w).abs() < 1e-6, "{why}: the last char ends at the right edge, not {}", last.x + last.advance);
        // The last line is left-aligned, as always.
        let (l2, j2) = (left.glyphs.iter().find(|g| g.char_start == fit).unwrap(), just.glyphs.iter().find(|g| g.char_start == fit).unwrap());
        assert!((j2.x - l2.x).abs() < 1e-6, "{why}: the last line is not justified");
    }
}

/// Thai is written without spaces between words; U+200B ZERO WIDTH SPACE marks where a line may
/// break. ภาษา|ไทย|เขียน|ติดกัน ("Thai is written joined up") ไม่มี|ช่องว่าง|ระหว่าง|คำ ("with no
/// spaces between words"), with one real space between the two phrases.
#[test]
fn justified_lines_dont_widen_zero_width_spaces() {
    if !have_fonts() {
        return;
    }
    let lay_out = |s: &str, align, w| {
        let mut t = TextData::new(s);
        t.style.font_size = 20.0;
        t.align_h = align;
        t.auto_resize = figcraft_doc::TextAutoResize::Height;
        layout(&t, w, None)
    };
    let chars_before = |s: &str, pat: &str| s.find(pat).map(|b| s[..b].chars().count()).unwrap();
    for (s, why) in [
        ("ภาษา\u{200B}ไทย\u{200B}เขียน\u{200B}ติดกัน ไม่มี\u{200B}ช่องว่าง\u{200B}ระหว่าง\u{200B}คำ", "the real space takes the extra room"),
        ("ภาษา\u{200B}ไทย\u{200B}เขียน\u{200B}ติดกัน\u{200B}ไม่มี\u{200B}ช่องว่าง\u{200B}ระหว่าง\u{200B}คำ", "no space to widen: as left-aligned"),
    ] {
        // A box that ends inside ช่องว่าง: the first line breaks at the U+200B before it.
        let word = chars_before(s, "ช่องว่าง");
        let natural = lay_out(s, TextAlignH::Left, None);
        let (a, b) = (natural.caret(word).0, natural.caret(word + 4).0);
        assert!(b > a, "{why}: chars need advances");
        let w = a + (b - a) / 2.0;
        let left = lay_out(s, TextAlignH::Left, Some(w));
        let just = lay_out(s, TextAlignH::Justified, Some(w));
        assert!(just.lines.len() >= 2 && just.lines[0].char_end == word, "{why}: {:?}", just.lines);
        let space = s.chars().position(|c| c == ' ');
        let extra = w - left.lines[0].width;
        assert!(extra > 0.0, "{why}");
        assert_eq!(left.glyphs.len(), just.glyphs.len());
        for (l, j) in left.glyphs.iter().zip(&just.glyphs).filter(|(g, _)| g.char_end <= word) {
            let want = if space.is_some_and(|sp| l.char_start > sp) { extra } else { 0.0 };
            assert!((j.x - l.x - want).abs() < 1e-6, "{why}: char {} moved {} (want {want})", l.char_start, j.x - l.x);
        }
    }
}
