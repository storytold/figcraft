//! A text layer edited on both sides of a branch merges character by character: edits of
//! different parts of the text merge, styled ranges and paragraph settings follow their
//! characters, and only edits of the same characters conflict (as the whole text, resolved for a
//! side).

use figcraft_color::{Color, Paint};
use figcraft_doc::text::{ListStyle, ParaList, StyleRun, TextAlignH, TextData};
use figcraft_doc::{Document, NodeId, NodeKind};

use crate::merge::{Key, Side, edits_for_test, plan};

/// A file with one text layer holding `text`, a branch of it and main.
fn files(text: TextData) -> (Document, Document, Document, NodeId) {
    let mut base = Document::new("File");
    let page = base.first_page().unwrap();
    let t = base.create(page, NodeKind::Text(text.into()), "T", 0.0, 0.0, 100.0, 20.0).unwrap();
    let mut branch = base.clone();
    branch.set_client_id(base.highest_id_space() + 1);
    let main = base.clone();
    (base, branch, main, t)
}

fn text(doc: &Document, t: NodeId) -> &TextData {
    doc.node(t).unwrap().kind.text().unwrap()
}

fn edit(doc: &mut Document, t: NodeId, f: impl FnOnce(&mut TextData)) {
    f(doc.get_mut(t).unwrap().kind.text_mut().unwrap());
}

/// Replace the first `from` in `t`'s characters with `to`, as typing does (char indices).
fn replace(doc: &mut Document, t: NodeId, from: &str, to: &str) {
    edit(doc, t, |d| {
        let at = d.characters.find(from).unwrap();
        let start = d.characters[..at].chars().count();
        d.replace_range(start, start + from.chars().count(), to);
    });
}

/// Merging either way gives the same text, which `check` checks; returns it.
fn merged(base: &Document, branch: &Document, main: &Document, t: NodeId) -> TextData {
    let p = plan(base, branch, main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    let mut out = Vec::new();
    for (into, from) in [(main, Side::Branch), (branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        assert!(doc.validate().is_empty());
        out.push(text(&doc, t).clone());
    }
    assert_eq!(out[0], out[1], "merging either way gives the same text");
    out.remove(0)
}

fn kind_conflict(base: &Document, branch: &Document, main: &Document, t: NodeId) {
    let p = plan(base, branch, main).unwrap();
    let keys: Vec<String> = p.conflicts.iter().map(|c| c.key.to_string()).collect();
    assert_eq!(keys, [format!("{t}/kind")]);
    // Resolving it takes that side's whole text.
    for side in [Side::Branch, Side::Main] {
        let (doc, _) = p.merge(main, Side::Branch, &|_: &Key| Some(side)).unwrap();
        let want = if side == Side::Branch { branch } else { main };
        assert_eq!(text(&doc, t), text(want, t));
    }
}

fn red() -> Option<Vec<Paint>> {
    Some(vec![Paint::solid(Color::from_rgb8_const(255, 0, 0))])
}

#[test]
fn edits_of_different_parts_of_a_text_merge() {
    let (base, mut branch, mut main, t) = files(TextData::new("Hello brave world"));
    replace(&mut branch, t, "Hello", "Hi");
    replace(&mut main, t, "world", "world!");
    replace(&mut main, t, "brave ", "");
    assert_eq!(merged(&base, &branch, &main, t).characters, "Hi world!");
}

#[test]
fn edits_of_the_same_characters_conflict() {
    let (base, mut branch, mut main, t) = files(TextData::new("Hello world"));
    replace(&mut branch, t, "world", "earth");
    replace(&mut main, t, "world", "there");
    kind_conflict(&base, &branch, &main, t);
    // Typing at the same place on both sides conflicts too (which goes first is a choice).
    let (base, mut branch, mut main, t) = files(TextData::new("Hello world"));
    replace(&mut branch, t, " ", " big ");
    replace(&mut main, t, " ", " new ");
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn the_same_edit_on_both_sides_is_kept_once() {
    let (base, mut branch, mut main, t) = files(TextData::new("Hello world"));
    replace(&mut branch, t, "world", "earth");
    replace(&mut branch, t, "Hello", "Hey");
    replace(&mut main, t, "world", "earth");
    assert_eq!(merged(&base, &branch, &main, t).characters, "Hey earth");
}

#[test]
fn styled_ranges_follow_their_characters() {
    // "def" is bold in the base. The branch types before it and turns "abc" red; main turns
    // "abc" 20 px and types after "def".
    let mut base_text = TextData::new("abc def");
    base_text.restyle(4, 7, |s| s.font_style = "Bold".into());
    let (base, mut branch, mut main, t) = files(base_text);
    replace(&mut branch, t, "abc", "new abc");
    edit(&mut branch, t, |d| d.restyle(4, 7, |s| s.fills = red()));
    edit(&mut main, t, |d| d.restyle(0, 3, |s| s.font_size = 20.0));
    replace(&mut main, t, "def", "def ghi");
    let m = merged(&base, &branch, &main, t);
    assert_eq!(m.characters, "new abc def ghi");
    let at = |i: usize| m.style_at(i);
    // "abc" takes both sides' changes; "def" stays bold wherever it moved.
    for i in 4..7 {
        assert!(at(i).fills == red() && at(i).font_size > at(0).font_size, "char {i}: {:?}", at(i));
    }
    for i in 8..11 {
        assert_eq!(at(i).font_style, "Bold", "char {i}");
    }
    // Typed text takes the style its side gave it, and nothing else is styled.
    assert_eq!(at(0), &m.style);
    assert_eq!(at(12), at(8), "typed at the end of a bold run, it grows the run");
    assert!(m.runs.windows(2).all(|w| w[0].end <= w[1].start), "runs stay sorted and apart");
}

#[test]
fn a_style_field_changed_both_ways_on_the_same_characters_conflicts() {
    let (base, mut branch, mut main, t) = files(TextData::new("abc def"));
    edit(&mut branch, t, |d| d.restyle(0, 3, |s| s.font_size = 20.0));
    edit(&mut main, t, |d| d.restyle(1, 2, |s| s.font_size = 30.0));
    replace(&mut main, t, "def", "xyz");
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn text_settings_merge_with_the_characters() {
    let (base, mut branch, mut main, t) = files(TextData::new("Hello world"));
    edit(&mut branch, t, |d| d.align_h = TextAlignH::Center);
    replace(&mut branch, t, "Hello", "Hi");
    replace(&mut main, t, "world", "there");
    let m = merged(&base, &branch, &main, t);
    assert_eq!((m.characters.as_str(), m.align_h), ("Hi there", TextAlignH::Center));
    // The same setting changed both ways conflicts as before.
    edit(&mut main, t, |d| d.align_h = TextAlignH::Right);
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn paragraph_settings_follow_their_paragraphs() {
    // The second paragraph is a bullet. The branch adds a paragraph before it; main edits the
    // last one.
    let mut base_text = TextData::new("one\ntwo\nthree");
    base_text.set_para_lists(4, 7, |p| p.list = ListStyle::Bulleted);
    let (base, mut branch, mut main, t) = files(base_text);
    edit(&mut branch, t, |d| d.replace_range(0, 0, "zero\n"));
    replace(&mut main, t, "three", "3");
    let m = merged(&base, &branch, &main, t);
    assert_eq!(m.characters, "zero\none\ntwo\n3");
    let lists: Vec<ListStyle> = (0..m.paragraph_count()).map(|p| m.para_list(p).list).collect();
    assert_eq!(lists, [ListStyle::None, ListStyle::None, ListStyle::Bulleted, ListStyle::None]);
}

#[test]
fn multi_byte_text_merges_by_character() {
    // Accents, a skin-toned emoji (two chars) and CJK: offsets are chars, never bytes.
    let mut base_text = TextData::new("héllo 👋🏽 wörld 世界");
    base_text.restyle(9, 14, |s| s.font_size = 30.0);
    let (base, mut branch, mut main, t) = files(base_text);
    replace(&mut branch, t, "héllo", "😀 hé");
    replace(&mut main, t, "世界", "世界!");
    replace(&mut main, t, "👋🏽", "👋🏿");
    let m = merged(&base, &branch, &main, t);
    assert_eq!(m.characters, "😀 hé 👋🏿 wörld 世界!");
    let big: String = m.characters.chars().enumerate().filter(|(i, _)| m.style_at(*i).font_size == 30.0).map(|(_, c)| c).collect();
    assert_eq!(big, "wörld");
}

#[test]
fn the_edit_script_is_short() {
    assert_eq!(edits_for_test("kitten", "sitting"), [(0, 1, "s".to_string()), (4, 5, "i".to_string()), (6, 6, "g".to_string())]);
    assert!(edits_for_test("same", "same").is_empty());
    assert_eq!(edits_for_test("", "新しい"), [(0, 0, "新しい".to_string())]);
}

/// A small xorshift, for repeatable random texts.
struct Rng(u64);

impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn text(&mut self, len: usize) -> String {
        const CHARS: &[char] = &['a', 'b', ' ', '\n', 'é', '👋', '\u{1f3fd}', '世', '\u{200d}', 'z'];
        (0..len).map(|_| CHARS[self.next(CHARS.len())]).collect()
    }

    /// `d` with a few random edits and restyles.
    fn edit(&mut self, d: &mut TextData) {
        for _ in 0..self.next(4) {
            let n = d.char_count();
            let start = self.next(n + 1);
            let end = start + self.next(n - start + 1).min(3);
            let len = self.next(4);
            let typed = self.text(len);
            d.replace_range(start, end, &typed);
        }
        if self.next(2) == 0 {
            let n = d.char_count();
            let start = self.next(n + 1);
            let size = 10.0 + self.next(3) as f64;
            d.restyle(start, (start + 2).min(n), |s| s.font_size = size);
        }
        if self.next(4) == 0 {
            let n = d.char_count();
            d.set_para_lists(0, n.min(1), |p| p.list = ListStyle::Numbered);
        }
    }
}

#[test]
fn the_edit_script_turns_the_base_into_the_side() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for _ in 0..500 {
        let (ol, xl) = (rng.next(20), rng.next(20));
        let (o, x) = (rng.text(ol), rng.text(xl));
        let mut out: Vec<char> = o.chars().collect();
        let edits = edits_for_test(&o, &x);
        assert!(edits.windows(2).all(|w| w[0].1 <= w[1].0), "edits in order, apart: {edits:?}");
        for (start, end, typed) in edits.iter().rev() {
            out.splice(start..end, typed.chars());
        }
        assert_eq!(out.into_iter().collect::<String>(), x, "{o:?} -> {x:?}: {edits:?}");
    }
}

#[test]
fn hostile_and_random_texts_merge_without_crashing() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // Texts both sides changed that merged without a conflict.
    let mut merged_both = 0;
    for _ in 0..400 {
        let len = rng.next(12);
        let mut base_text = TextData::new(rng.text(len));
        rng.edit(&mut base_text);
        let (base, mut branch, mut main, t) = files(base_text);
        edit(&mut branch, t, |d| rng.edit(d));
        edit(&mut main, t, |d| rng.edit(d));
        let p = plan(&base, &branch, &main).unwrap();
        let pick = |s: Side| move |_: &Key| Some(s);
        let (a, _) = p.merge(&main, Side::Branch, &pick(Side::Branch)).unwrap();
        let (b, _) = p.merge(&branch, Side::Main, &pick(Side::Branch)).unwrap();
        let (ta, tb) = (text(&a, t), text(&b, t));
        assert_eq!(ta.characters, tb.characters);
        let n = ta.char_count();
        assert!(ta.runs.iter().all(|r| r.start < r.end && r.end <= n), "runs inside the text: {ta:?}");
        assert!(ta.paragraphs.is_empty() || ta.paragraphs.len() == ta.paragraph_count());
        let changed = |d: &Document| text(d, t) != text(&base, t);
        merged_both += usize::from(p.conflicts.is_empty() && changed(&branch) && changed(&main));
        if p.conflicts.is_empty() && !changed(&branch) {
            assert_eq!(ta, text(&main, t), "a side that left the text alone takes the other's");
        }
    }
    assert!(merged_both > 0, "some texts changed on both sides merge");
    // Runs past the end of the text (a hostile file), and paragraph lists longer than the text.
    let mut junk = TextData::new("abc");
    junk.runs = vec![StyleRun { start: 2, end: usize::MAX, style: Default::default() }];
    junk.paragraphs = vec![ParaList::default(); 9];
    let (base, mut branch, mut main, t) = files(junk);
    replace(&mut branch, t, "a", "A");
    replace(&mut main, t, "c", "C");
    let p = plan(&base, &branch, &main).unwrap();
    let _ = p.merge(&main, Side::Branch, &|_| Some(Side::Main));
}

#[test]
fn long_texts_with_scattered_edits_merge_quickly() {
    // Many edits all over a long text on each side: past the edit-script budget the changed
    // middle is one edit, which conflicts instead of taking long.
    let words: String = (0..40_000).map(|i| format!("w{i} ")).collect();
    let (base, mut branch, mut main, t) = files(TextData::new(words));
    edit(&mut branch, t, |d| d.characters = d.characters.replace('7', "seven"));
    edit(&mut main, t, |d| d.characters = d.characters.replace('3', "three"));
    kind_conflict(&base, &branch, &main, t);
    // A few edits far apart in the same long text still merge.
    let (base, mut branch, mut main, t) = files(text(&base, t).clone());
    replace(&mut branch, t, "w10 ", "w10 ten ");
    replace(&mut main, t, "w39990 ", "w39990 end ");
    let m = merged(&base, &branch, &main, t);
    assert!(m.characters.contains("w10 ten w11") && m.characters.contains("w39990 end w39991"));
}
