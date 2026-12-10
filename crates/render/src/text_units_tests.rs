//! Text animated by word draws all of a word's ink with it: its fill, its stroke and its underline
//! fade and slide together, so nothing is left behind where the word rests.

use figcraft_color::Paint;
use figcraft_doc::anim::motion::{Clip, ClipKind, ClipMode, Ease, TextSplit, evaluate};
use figcraft_doc::{Document, NodeKind, TextDecoration};

use super::paint_behaviour_tests::{hex, page, render};

/// An underlined, outlined black "ab cd" at (20, 20), 40 px, with one clip of `kind` by word.
fn underlined(kind: ClipKind) -> Option<(Document, figcraft_doc::NodeId)> {
    figcraft_text::scan_system_fonts();
    let (mut d, p) = page();
    let mut td = figcraft_doc::TextData::new("ab cd");
    td.style.font_size = 40.0;
    td.style.decoration = TextDecoration::Underline;
    let t = d.create(p, NodeKind::Text(td.into()), "T", 20.0, 20.0, 1.0, 1.0).unwrap();
    let n = d.get_mut(t).unwrap();
    n.fills = vec![Paint::solid(hex("#000000"))];
    n.strokes = vec![Paint::solid(hex("#000000"))];
    n.stroke.weight = 3.0;
    (n.width, n.height) = figcraft_text::auto_size(n)?;
    let mut c = Clip::new(kind, ClipMode::In).dur(200).ease(Ease::Linear).split_by(TextSplit::Word);
    c.stagger_ms = 100;
    n.motion.clips.push(c);
    Some((d, p))
}

/// Pixels darker than mid grey in rows `ys` of the 200 × 200 view.
fn ink(pix: &tiny_skia::Pixmap, ys: std::ops::Range<u32>) -> usize {
    ys.flat_map(|y| (0..200).map(move |x| (x, y))).filter(|(x, y)| super::paint_behaviour_tests::px(pix, *x, *y)[0] < 128).count()
}

#[test]
fn a_word_fading_in_fades_its_stroke_and_underline_too() {
    let Some((d, p)) = underlined(ClipKind::Opacity) else {
        eprintln!("no font to draw text with; skipping");
        return;
    };
    let rest = render(&evaluate(&d, p, 1000.0));
    if ink(&rest, 0..200) == 0 {
        eprintln!("no font to draw text with; skipping");
        return;
    }
    assert_eq!(ink(&render(&evaluate(&d, p, 0.0)), 0..200), 0, "nothing of a word shows before it fades in");
}

#[test]
fn a_word_sliding_in_takes_its_stroke_and_underline_along() {
    let Some((d, p)) = underlined(ClipKind::Position) else {
        eprintln!("no font to draw text with; skipping");
        return;
    };
    let n = d.node(d.node(p).unwrap().children[0]).unwrap();
    let bottom = (20.0 + n.height + 6.0) as u32;
    let rest = render(&evaluate(&d, p, 1000.0));
    if ink(&rest, 0..bottom) == 0 {
        eprintln!("no font to draw text with; skipping");
        return;
    }
    // Each word waits 100 px below its place: the text's own rows are empty, the ink is lower down.
    let away = render(&evaluate(&d, p, 0.0));
    assert_eq!(ink(&away, 0..bottom), 0, "no fill, outline or underline is left where the words rest");
    assert!(ink(&away, bottom..200) > 0, "the words and their underline are below");
}
