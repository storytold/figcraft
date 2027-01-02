//! A text layer edited on both sides of a branch merges character by character: edits of
//! different parts of the text merge, styled ranges and paragraph settings follow their
//! characters, and only edits of the same characters conflict (as the whole text, resolved for a
//! side).

use figcraft_color::{Color, Paint};
use figcraft_doc::text::{ListStyle, ParaList, StyleRun, TextAlignH, TextData, TextDirection};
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
fn typing_just_before_text_the_other_side_replaced_merges() {
    // One side types "big " before "red", the other replaces "red": the typing goes first, either
    // way round.
    for insert_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("red car"));
        let (inserts, replaces) = if insert_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(inserts, t, |d| d.replace_range(0, 0, "big "));
        replace(replaces, t, "red", "tan");
        assert_eq!(merged(&base, &branch, &main, t).characters, "big tan car");
    }
    // Typing different text at the same place still conflicts.
    let (base, mut branch, mut main, t) = files(TextData::new("red car"));
    edit(&mut branch, t, |d| d.replace_range(0, 0, "big "));
    edit(&mut main, t, |d| d.replace_range(0, 0, "old "));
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
fn deleting_a_line_break_before_an_empty_paragraph_the_other_side_listed_conflicts() {
    // "a\n" ends with an empty paragraph. One side deletes the line break, the other makes that
    // empty paragraph a bullet: either way round, the bullet would be lost, so they conflict.
    let bullet_last = |d: &mut TextData| {
        d.paragraphs = vec![ParaList::default(), ParaList { list: ListStyle::Bulleted, ..ParaList::default() }];
    };
    for delete_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\n"));
        let (deletes, lists_it) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(deletes, t, "\n", "");
        edit(lists_it, t, bullet_last);
        assert_eq!(text(lists_it, t).para_list(1).list, ListStyle::Bulleted);
        kind_conflict(&base, &branch, &main, t);
    }
    // Listing the paragraph that stays still merges.
    let (base, mut branch, mut main, t) = files(TextData::new("a\n"));
    replace(&mut branch, t, "\n", "");
    edit(&mut main, t, |d| d.set_para_lists(0, 1, |p| p.list = ListStyle::Bulleted));
    let m = merged(&base, &branch, &main, t);
    assert_eq!((m.characters.as_str(), lists(&m)), ("a", vec![ListStyle::Bulleted]));
}

#[test]
fn deleting_characters_the_other_side_restyled_conflicts() {
    // One side deletes or retypes "b", the other makes it 20 px: either way round, the size would
    // be lost with the character, so they conflict.
    for to in ["", "x"] {
        for delete_on_branch in [true, false] {
            let (base, mut branch, mut main, t) = files(TextData::new("abc"));
            let (deletes, restyles) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            replace(deletes, t, "b", to);
            edit(restyles, t, |d| d.restyle(1, 2, |s| s.font_size = 20.0));
            kind_conflict(&base, &branch, &main, t);
        }
    }
    // Restyling a character next to the deleted one still merges.
    let (base, mut branch, mut main, t) = files(TextData::new("abc"));
    replace(&mut branch, t, "b", "");
    edit(&mut main, t, |d| d.restyle(2, 3, |s| s.font_size = 20.0));
    let m = merged(&base, &branch, &main, t);
    assert_eq!((m.characters.as_str(), m.style_at(1).font_size), ("ac", 20.0));
}

#[test]
fn of_equal_characters_the_one_whose_style_a_side_kept_is_the_one_kept() {
    // "aa" with the first "a" red. One side deletes the red "a", the other makes it 20 px: the
    // plain "a" left is not the one restyled, so either way round they conflict.
    let base_text = || {
        let mut d = TextData::new("aa");
        d.restyle(0, 1, |s| s.fills = red());
        d
    };
    for delete_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(base_text());
        let (deletes, restyles) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(deletes, t, |d| d.replace_range(0, 1, ""));
        edit(restyles, t, |d| d.restyle(0, 1, |s| s.font_size = 20.0));
        kind_conflict(&base, &branch, &main, t);
    }
    // Restyling the plain "a" that is left merges onto it.
    let (base, mut branch, mut main, t) = files(base_text());
    edit(&mut branch, t, |d| d.replace_range(0, 1, ""));
    edit(&mut main, t, |d| d.restyle(1, 2, |s| s.font_size = 20.0));
    let m = merged(&base, &branch, &main, t);
    assert_eq!(m.characters, "a");
    assert!(m.style_at(0).fills != red() && m.style_at(0).font_size > m.style.font_size, "{:?}", m.style_at(0));
    // Typing a red "a" before a plain one the other side makes 20 px: the typed one is the red one.
    for type_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a b"));
        let (types, restyles) = if type_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(types, t, |d| {
            d.replace_range(0, 0, "a");
            d.restyle(0, 1, |s| s.fills = red());
        });
        edit(restyles, t, |d| d.restyle(0, 1, |s| s.font_size = 20.0));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "aa b");
        let (typed, kept) = (m.style_at(0), m.style_at(1));
        assert!(typed.fills == red() && typed.font_size < kept.font_size && kept.fills != red(), "{:?}", m.runs);
    }
    // Deleting the red "a" and typing "b" on the other side of the plain one: the plain "a" is
    // still the one kept, so making it 20 px merges onto it and making the deleted one 20 px
    // conflicts, either way round. (the red "a", where "b" is typed, the text then)
    for (r, at, want) in [(0, 1, "ab"), (1, 0, "ba")] {
        let kept_at = want.find('a').unwrap();
        for (restyled, conflicts) in [(1 - r, false), (r, true)] {
            for delete_on_branch in [true, false] {
                let mut base_text = TextData::new("aa");
                base_text.restyle(r, r + 1, |s| s.fills = red());
                let (base, mut branch, mut main, t) = files(base_text);
                let (deletes, restyles) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
                edit(deletes, t, |d| {
                    d.replace_range(r, r + 1, "");
                    d.replace_range(at, at, "b");
                });
                assert_eq!(text(deletes, t).characters, want);
                edit(restyles, t, |d| d.restyle(restyled, restyled + 1, |s| s.font_size = 20.0));
                if conflicts {
                    kind_conflict(&base, &branch, &main, t);
                } else {
                    let m = merged(&base, &branch, &main, t);
                    assert_eq!(m.characters, want);
                    let (a, b) = (m.style_at(kept_at), m.style_at(1 - kept_at));
                    assert!(a.font_size > b.font_size && a.fills != red() && b.fills != red(), "{:?}", m.runs);
                }
            }
        }
    }
}

#[test]
fn moving_a_style_between_equal_characters_merges_with_a_restyle_of_both() {
    // "aa" with the first "a" red. One side moves the red to the second "a" (and maybe types
    // elsewhere), the other makes both 20 px: either way round, "aa" keeps the moved red and the
    // size on both.
    for typed in ["", " b"] {
        for move_on_branch in [true, false] {
            let mut base_text = TextData::new("aa");
            base_text.restyle(0, 1, |s| s.fills = red());
            let plain = base_text.style.fills.clone();
            let (base, mut branch, mut main, t) = files(base_text);
            let (moves, sizes) = if move_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            edit(moves, t, |d| {
                d.restyle(0, 1, |s| s.fills = plain.clone());
                d.restyle(1, 2, |s| s.fills = red());
                d.replace_range(2, 2, typed);
            });
            edit(sizes, t, |d| d.restyle(0, 2, |s| s.font_size = 20.0));
            let m = merged(&base, &branch, &main, t);
            assert_eq!(m.characters, format!("aa{typed}"));
            assert!(m.style_at(0).fills != red() && m.style_at(1).fills == red(), "{:?}", m.runs);
            assert!((0..2).all(|i| m.style_at(i).font_size == 20.0), "{:?}", m.runs);
        }
    }
}

#[test]
fn joined_paragraphs_keep_the_first_ones_settings() {
    // "a\nb": one side deletes the line break, the other bullets "a". Joined, as editing joins
    // them, the paragraph keeps the first one's settings: one bullet, either way round.
    for join_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
        let (joins, lists_it) = if join_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(joins, t, "\n", "");
        edit(lists_it, t, |d| d.set_para_lists(0, 1, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!((m.characters.as_str(), lists(&m)), ("ab", vec![ListStyle::Bulleted]));
    }
    // The same when the side that bullets "a" also rewrites it as "x".
    for join_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
        let (joins, lists_it) = if join_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(joins, t, "\n", "");
        replace(lists_it, t, "a", "x");
        edit(lists_it, t, |d| d.set_para_lists(0, 1, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!((m.characters.as_str(), lists(&m)), ("xb", vec![ListStyle::Bulleted]));
    }
    // Bulleting only "b", whose settings the join drops, conflicts, with "a" rewritten or not.
    for rewrite in [false, true] {
        for join_on_branch in [true, false] {
            let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
            let (joins, lists_it) = if join_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            replace(joins, t, "\n", "");
            if rewrite {
                replace(lists_it, t, "a", "x");
            }
            edit(lists_it, t, |d| d.set_para_lists(2, 3, |p| p.list = ListStyle::Bulleted));
            assert_eq!(text(lists_it, t).para_list(1).list, ListStyle::Bulleted);
            kind_conflict(&base, &branch, &main, t);
        }
    }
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

fn lists(m: &TextData) -> Vec<ListStyle> {
    (0..m.paragraph_count()).map(|p| m.para_list(p).list).collect()
}

#[test]
fn a_paragraph_added_before_the_first_keeps_its_own_settings() {
    // One side adds a paragraph before the first; the other makes the first a bullet. The bullet
    // stays on the first paragraph, which is now the second, whichever side did what.
    for prepend_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("one\ntwo"));
        let (adds, lists_it) = if prepend_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(adds, t, |d| d.replace_range(0, 0, "zero\n"));
        edit(lists_it, t, |d| d.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "zero\none\ntwo");
        assert_eq!(lists(&m), [ListStyle::None, ListStyle::Bulleted, ListStyle::None]);
    }
    // The side that adds it can list it too, and the other side's change still follows "one".
    let (base, mut branch, mut main, t) = files(TextData::new("one\ntwo"));
    edit(&mut branch, t, |d| {
        d.replace_range(0, 0, "zero\n");
        d.set_para_lists(0, 4, |p| p.list = ListStyle::Numbered);
    });
    edit(&mut main, t, |d| d.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted));
    let m = merged(&base, &branch, &main, t);
    assert_eq!(lists(&m), [ListStyle::Numbered, ListStyle::Bulleted, ListStyle::None]);
}

#[test]
fn a_paragraph_whose_text_is_replaced_keeps_the_other_sides_settings() {
    // One side rewrites the last paragraph's whole text; the other makes it a bullet. It stays a
    // bullet, whichever side did what, and the same for a text of one paragraph.
    for (text, from, to, at) in [("one\ntwo", "two", "xyz", 4), ("two", "two", "xyz", 0)] {
        for rewrite_on_branch in [true, false] {
            let (base, mut branch, mut main, t) = files(TextData::new(text));
            let (rewrites, lists_it) = if rewrite_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            replace(rewrites, t, from, to);
            edit(lists_it, t, |d| d.set_para_lists(at, at + 3, |p| p.list = ListStyle::Bulleted));
            let m = merged(&base, &branch, &main, t);
            assert_eq!(m.characters, text.replace(from, to));
            assert_eq!(lists(&m).last(), Some(&ListStyle::Bulleted), "{text:?}, rewritten on the branch: {rewrite_on_branch}");
        }
    }
    // Rewritten with a line break at its end, or deleted with its line break, it is no longer the
    // same paragraph: the other side's bullet would be lost, so they conflict, either way round,
    // also when the side that bullets it types before it.
    for (text, from, to) in [("one\ntwo", "two", "xyz\n"), ("one\ntwo\nthree", "two\n", "")] {
        for prefix in ["", "!!"] {
            for rewrite_on_branch in [true, false] {
                let (base, mut branch, mut main, t) = files(TextData::new(text));
                let (rewrites, lists_it) = if rewrite_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
                replace(rewrites, t, from, to);
                edit(lists_it, t, |d| {
                    d.replace_range(0, 0, prefix);
                    d.set_para_lists(4 + prefix.len(), 7 + prefix.len(), |p| p.list = ListStyle::Bulleted);
                });
                kind_conflict(&base, &branch, &main, t);
            }
        }
    }
    // Its settings changed both ways conflict.
    let (base, mut branch, mut main, t) = files(TextData::new("one\ntwo"));
    replace(&mut branch, t, "two", "xyz");
    edit(&mut branch, t, |d| d.set_para_lists(4, 7, |p| p.list = ListStyle::Numbered));
    edit(&mut main, t, |d| d.set_para_lists(4, 7, |p| p.list = ListStyle::Bulleted));
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn text_typed_over_a_paragraph_is_that_paragraph() {
    // "\nb": one side deletes the line break, the other rewrites "b" as "x" and lists a paragraph.
    // A bullet on the deleted empty paragraph would be lost, so they conflict; one on the
    // paragraph that stays follows "x". Either way round.
    // (the paragraph listed, its chars, whether that conflicts)
    for (para, chars, conflicts) in [(0, 0..0, true), (1, 1..2, false)] {
        for delete_on_branch in [true, false] {
            let (base, mut branch, mut main, t) = files(TextData::new("\nb"));
            let (deletes, rewrites) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            replace(deletes, t, "\n", "");
            edit(rewrites, t, |d| d.set_para_lists(chars.start, chars.end, |p| p.list = ListStyle::Bulleted));
            replace(rewrites, t, "b", "x");
            assert_eq!(text(rewrites, t).para_list(para).list, ListStyle::Bulleted);
            if conflicts {
                kind_conflict(&base, &branch, &main, t);
            } else {
                let m = merged(&base, &branch, &main, t);
                assert_eq!((m.characters.as_str(), lists(&m)), ("x", vec![ListStyle::Bulleted]));
            }
        }
    }
}

#[test]
fn a_listed_paragraph_between_line_breaks_is_not_lost() {
    // "a\nb": one side deletes the line break, the other types a second one before "b" and lists
    // the empty paragraph between them. The bullet would be lost, so they conflict, either way
    // round; left plain, the edits merge.
    for listed in [true, false] {
        for delete_on_branch in [true, false] {
            let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
            let (deletes, adds) = if delete_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            replace(deletes, t, "\n", "");
            edit(adds, t, |d| {
                d.replace_range(2, 2, "\n");
                if listed {
                    d.set_para_lists(2, 2, |p| p.list = ListStyle::Bulleted);
                }
            });
            if listed {
                assert_eq!(lists(text(adds, t)), [ListStyle::None, ListStyle::Bulleted, ListStyle::None]);
                kind_conflict(&base, &branch, &main, t);
            } else {
                assert_eq!(merged(&base, &branch, &main, t).characters, "a\nb");
            }
        }
    }
}

#[test]
fn an_empty_paragraph_filled_in_keeps_the_other_sides_settings() {
    // "a\n": one side types "b" and a line break in the empty last paragraph, the other makes it
    // a bullet. "b" is the bullet, either way round.
    for type_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\n"));
        let (types, lists_it) = if type_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(types, t, |d| d.replace_range(2, 2, "b\n"));
        edit(lists_it, t, |d| d.set_para_lists(2, 2, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "a\nb\n");
        assert_eq!(lists(&m).get(..2), Some(&[ListStyle::None, ListStyle::Bulleted][..]));
    }
}

#[test]
fn a_rewritten_paragraph_the_other_side_ends_with_a_line_break_keeps_its_settings() {
    // "a\nb": one side rewrites "b" as "x", the other types a line break after "b" and makes it a
    // bullet. "x" is the bullet, either way round.
    for rewrite_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
        let (rewrites, lists_it) = if rewrite_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(rewrites, t, "b", "x");
        edit(lists_it, t, |d| {
            d.replace_range(3, 3, "\n");
            d.set_para_lists(2, 3, |p| p.list = ListStyle::Bulleted);
        });
        assert_eq!(text(lists_it, t).para_list(1).list, ListStyle::Bulleted);
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "a\nx\n");
        assert_eq!(lists(&m).get(..2), Some(&[ListStyle::None, ListStyle::Bulleted][..]));
    }
}

#[test]
fn an_empty_paragraph_filled_in_with_a_line_break_keeps_both_sides_settings() {
    // "a\n\nc": one side types "b" and a line break in the empty middle paragraph and numbers the
    // empty paragraph that follows; the other makes the empty middle paragraph a bullet. "b" is
    // the bullet and the paragraph after it stays numbered, either way round.
    for type_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\n\nc"));
        let (types, lists_it) = if type_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(types, t, |d| {
            d.replace_range(2, 2, "b\n");
            d.set_para_lists(4, 4, |p| p.list = ListStyle::Numbered);
        });
        assert_eq!(lists(text(types, t)), [ListStyle::None, ListStyle::None, ListStyle::Numbered, ListStyle::None]);
        edit(lists_it, t, |d| d.set_para_lists(2, 2, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "a\nb\n\nc");
        assert_eq!(lists(&m), [ListStyle::None, ListStyle::Bulleted, ListStyle::Numbered, ListStyle::None]);
    }
}

#[test]
fn different_settings_of_the_same_paragraph_merge() {
    // One side bullets the paragraph, the other sets it right to left: it is both, either way
    // round.
    for bullet_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("one\ntwo"));
        let (bullets, turns) = if bullet_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(bullets, t, |d| d.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted));
        edit(turns, t, |d| d.set_para_lists(0, 3, |p| p.direction = TextDirection::Rtl));
        let m = merged(&base, &branch, &main, t);
        assert_eq!((m.para_list(0).list, m.para_list(0).direction), (ListStyle::Bulleted, TextDirection::Rtl));
        assert_eq!(m.para_list(1), ParaList::default());
    }
    // The same setting changed both ways still conflicts.
    let (base, mut branch, mut main, t) = files(TextData::new("one\ntwo"));
    edit(&mut branch, t, |d| d.set_para_lists(0, 3, |p| p.direction = TextDirection::Rtl));
    edit(&mut main, t, |d| d.set_para_lists(0, 3, |p| p.direction = TextDirection::Ltr));
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn a_start_lost_to_the_other_sides_list_change_conflicts() {
    // A numbered paragraph: one side bullets it, the other starts it at 5. Either way round it
    // conflicts, and resolving it for the numbered side keeps the start.
    // So does setting a start back to 1.
    for (from, to) in [(0, 4), (4, 0)] {
        for bullet_on_branch in [true, false] {
            let mut numbered = TextData::new("one");
            numbered.set_para_lists(0, 3, |p| {
                p.list = ListStyle::Numbered;
                p.start_offset = from;
            });
            let (base, mut branch, mut main, t) = files(numbered);
            let (bullets, starts) = if bullet_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
            edit(bullets, t, |d| d.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted));
            edit(starts, t, |d| d.set_para_lists(0, 3, |p| p.start_offset = to));
            kind_conflict(&base, &branch, &main, t);
        }
    }
}

#[test]
fn a_level_lost_to_the_other_side_removing_the_list_conflicts() {
    // A bullet: one side removes the bullet, the other indents it a level. Either way round.
    for plain_on_branch in [true, false] {
        let mut bulleted = TextData::new("one");
        bulleted.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted);
        let (base, mut branch, mut main, t) = files(bulleted);
        let (plains, indents) = if plain_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(plains, t, |d| d.set_para_lists(0, 3, |p| p.list = ListStyle::None));
        edit(indents, t, |d| d.set_para_lists(0, 3, |p| p.indent = 1));
        kind_conflict(&base, &branch, &main, t);
    }
}

#[test]
fn a_shared_change_next_to_one_sides_change_merges() {
    // "abc": both sides change "b" to "B", one also changes "c" to "C". Either way round.
    for both_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("abc"));
        let (both, one) = if both_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(both, t, "bc", "BC");
        replace(one, t, "b", "B");
        assert_eq!(merged(&base, &branch, &main, t).characters, "aBC");
    }
    // Both delete "b", one also deletes "c".
    for both_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("abc"));
        let (both, one) = if both_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(both, t, "bc", "");
        replace(one, t, "b", "");
        assert_eq!(merged(&base, &branch, &main, t).characters, "a");
    }
    // Different changes of "b" still conflict.
    let (base, mut branch, mut main, t) = files(TextData::new("abc"));
    replace(&mut branch, t, "bc", "BC");
    replace(&mut main, t, "b", "X");
    kind_conflict(&base, &branch, &main, t);
}

#[test]
fn a_change_past_the_budget_is_not_matched_char_by_char() {
    // One side changes so much of "head a…z" that its change is one edit: the other's change of an
    // "m" both kept in the middle conflicts, and its change outside the edit merges.
    let base_text = format!("head a{}z", "m".repeat(2000));
    let big = format!("head A{}{}{}Z", "x".repeat(700), "m".repeat(600), "x".repeat(700));
    let middle = "head a".len() + 1000;
    let (base, mut branch, mut main, t) = files(TextData::new(&base_text));
    edit(&mut branch, t, |d| d.replace_range(0, d.char_count(), &big));
    edit(&mut main, t, |d| d.replace_range(middle, middle + 1, "q"));
    kind_conflict(&base, &branch, &main, t);
    let (base, mut branch, mut main, t) = files(TextData::new(&base_text));
    edit(&mut branch, t, |d| d.replace_range(0, d.char_count(), &big));
    replace(&mut main, t, "head", "HEAD");
    assert_eq!(merged(&base, &branch, &main, t).characters, big.replace("head", "HEAD"));
}

#[test]
fn a_split_paragraph_keeps_each_sides_settings() {
    // "alpha beta": one side breaks the line before "beta" and numbers the new paragraph, the
    // other bullets the paragraph. "alpha" is the bullet and "beta" stays numbered, either way
    // round.
    for split_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("alpha beta"));
        let (splits, lists_it) = if split_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(splits, t, |d| {
            d.replace_range(6, 6, "\n");
            d.set_para_lists(7, 11, |p| p.list = ListStyle::Numbered);
        });
        edit(lists_it, t, |d| d.set_para_lists(0, 10, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "alpha \nbeta");
        assert_eq!(lists(&m), [ListStyle::Bulleted, ListStyle::Numbered]);
    }
    // The same when the bulleting side also rewrites "beta", so the new paragraph keeps none of
    // the base chars.
    for split_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("alpha beta"));
        let (splits, rewrites) = if split_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(splits, t, |d| {
            d.replace_range(6, 6, "\n");
            d.set_para_lists(7, 11, |p| p.list = ListStyle::Numbered);
        });
        edit(rewrites, t, |d| {
            d.set_para_lists(0, 10, |p| p.list = ListStyle::Bulleted);
            d.replace_range(6, 10, "BETA");
        });
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "alpha \nBETA");
        assert_eq!(lists(&m), [ListStyle::Bulleted, ListStyle::Numbered]);
    }
    // The same when the splitting side also rewrites the first half: "RED" is still the bulleted
    // paragraph's first half, so both halves take the bullet, either way round.
    for split_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("red blue"));
        let (splits, lists_it) = if split_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        replace(splits, t, "red ", "RED\n");
        edit(lists_it, t, |d| d.set_para_lists(0, 8, |p| p.list = ListStyle::Bulleted));
        let m = merged(&base, &branch, &main, t);
        assert_eq!(m.characters, "RED\nblue");
        assert_eq!(lists(&m), [ListStyle::Bulleted, ListStyle::Bulleted]);
    }
    // Left as it was after the split, the new paragraph takes the other side's bullet too.
    let (base, mut branch, mut main, t) = files(TextData::new("alpha beta"));
    edit(&mut branch, t, |d| d.replace_range(6, 6, "\n"));
    edit(&mut main, t, |d| d.set_para_lists(0, 10, |p| p.list = ListStyle::Bulleted));
    assert_eq!(lists(&merged(&base, &branch, &main, t)), [ListStyle::Bulleted, ListStyle::Bulleted]);
}

#[test]
fn list_changes_to_different_paragraphs_merge() {
    // "a\nb": one side bullets both and clears "b", the other numbers both and clears "a". The
    // layers' fallback lists differ, but the paragraphs' own changes don't meet. Either way round.
    for bullet_on_branch in [true, false] {
        let (base, mut branch, mut main, t) = files(TextData::new("a\nb"));
        let (bullets, numbers) = if bullet_on_branch { (&mut branch, &mut main) } else { (&mut main, &mut branch) };
        edit(bullets, t, |d| {
            d.set_para_lists(0, 3, |p| p.list = ListStyle::Bulleted);
            d.set_para_lists(2, 3, |p| p.list = ListStyle::None);
        });
        edit(numbers, t, |d| {
            d.set_para_lists(0, 3, |p| p.list = ListStyle::Numbered);
            d.set_para_lists(0, 1, |p| p.list = ListStyle::None);
        });
        assert_ne!(text(&branch, t).list, text(&main, t).list, "the fallbacks differ");
        let m = merged(&base, &branch, &main, t);
        assert_eq!(lists(&m), [ListStyle::Bulleted, ListStyle::Numbered]);
    }
}

#[test]
fn the_same_edit_with_different_formatting_conflicts() {
    // Both sides type " big", one at 20 px and the other at 30 px.
    let (base, mut branch, mut main, t) = files(TextData::new("a dog"));
    for (doc, size) in [(&mut branch, 20.0), (&mut main, 30.0)] {
        replace(doc, t, "a", "a big");
        edit(doc, t, |d| d.restyle(2, 5, |s| s.font_size = size));
    }
    kind_conflict(&base, &branch, &main, t);
    // Both add the same paragraph, as a bullet on one side and a numbered item on the other.
    let (base, mut branch, mut main, t) = files(TextData::new("one"));
    for (doc, list) in [(&mut branch, ListStyle::Bulleted), (&mut main, ListStyle::Numbered)] {
        replace(doc, t, "one", "one\ntwo");
        edit(doc, t, |d| d.set_para_lists(4, 7, |p| p.list = list));
    }
    assert!(!text(&branch, t).paragraphs.is_empty(), "kept per paragraph");
    kind_conflict(&base, &branch, &main, t);
    // The same, with the list kept for the whole layer: one side lists every paragraph, the other
    // leaves them plain.
    let (base, mut branch, mut main, t) = files(TextData::new("one"));
    for doc in [&mut branch, &mut main] {
        replace(doc, t, "one", "one\ntwo");
    }
    edit(&mut branch, t, |d| {
        d.paragraphs.clear();
        d.list = ListStyle::Bulleted;
    });
    assert!([&base, &branch, &main].iter().all(|d| text(d, t).paragraphs.is_empty()), "kept for the layer");
    kind_conflict(&base, &branch, &main, t);
    // The same edit formatted the same way is kept once, with its formatting.
    let (base, mut branch, mut main, t) = files(TextData::new("a dog"));
    for doc in [&mut branch, &mut main] {
        replace(doc, t, "a", "a big");
        edit(doc, t, |d| d.restyle(2, 5, |s| s.font_size = 20.0));
    }
    let m = merged(&base, &branch, &main, t);
    assert_eq!((m.characters.as_str(), m.style_at(3).font_size), ("a big dog", 20.0));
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

#[test]
fn formatting_inside_a_change_past_the_budget_conflicts() {
    // The branch's scattered edits are one change from the first "7" to the last; main only
    // restyles a word, or lists a paragraph, inside it. Neither is lost: they conflict.
    let words: String = (0..40_000).map(|i| if i % 1000 == 999 { format!("w{i}\n") } else { format!("w{i} ") }).collect();
    let at = |d: &TextData, word: &str| d.characters[..d.characters.find(word).unwrap()].chars().count();
    let (base, mut branch, main, t) = files(TextData::new(words));
    edit(&mut branch, t, |d| d.characters = d.characters.replace('7', "seven"));
    let mut styled = main.clone();
    edit(&mut styled, t, |d| {
        let i = at(d, "w20000 ");
        d.restyle(i, i + 6, |s| s.font_size = 40.0);
    });
    kind_conflict(&base, &branch, &styled, t);
    let mut listed = main.clone();
    edit(&mut listed, t, |d| {
        let i = at(d, "w20000 ");
        d.set_para_lists(i, i + 1, |p| p.list = ListStyle::Bulleted);
    });
    kind_conflict(&base, &branch, &listed, t);
    // Formatting before the change still merges.
    let mut before = main;
    edit(&mut before, t, |d| d.restyle(0, 2, |s| s.font_size = 40.0));
    let m = merged(&base, &branch, &before, t);
    assert_eq!((m.style_at(0).font_size, m.characters.contains("wseven ")), (40.0, true));
}
