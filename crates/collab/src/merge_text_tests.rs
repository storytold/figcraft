//! A text layer changed on both sides merges run by run: edits to different styled runs are all
//! kept, and only a run both sides edited conflicts.

use figcraft_doc::{Document, ListStyle, NodeId, NodeKind, TextAlignH, TextData, WrapStyle};
use serde_json::Value;

use crate::change::Prop;
use crate::merge::{Key, Side, plan};
use crate::sim::Rng;

/// A file with one text "Hello brave world" whose "brave" is larger (three runs), a branch of it
/// and main.
fn files() -> (Document, Document, Document, NodeId) {
    let mut t = TextData::new("Hello brave world");
    t.restyle(6, 11, |s| s.font_size *= 2.0);
    files_with(t)
}

/// A file with one text `t`, a branch of it and main.
fn files_with(t: TextData) -> (Document, Document, Document, NodeId) {
    let mut base = Document::new("File");
    let page = base.first_page().unwrap();
    let id = base.create(page, NodeKind::Text(t.into()), "T", 0.0, 0.0, 200.0, 40.0).unwrap();
    let mut branch = base.clone();
    branch.set_client_id(base.highest_id_space() + 1);
    let main = base.clone();
    (base, branch, main, id)
}

fn edit(doc: &mut Document, id: NodeId, f: impl FnOnce(&mut TextData)) {
    let NodeKind::Text(t) = &mut doc.get_mut(id).unwrap().kind else { panic!("not text") };
    f(t);
}

fn text(doc: &Document, id: NodeId) -> &TextData {
    let NodeKind::Text(t) = &doc.node(id).unwrap().kind else { panic!("not text") };
    t
}

/// The size of the char that starts `word` in `t`.
fn size_of(t: &TextData, word: &str) -> f64 {
    let at = t.characters.find(word).unwrap();
    t.style_at(t.characters[..at].chars().count()).font_size
}

#[test]
fn edits_to_different_runs_all_merge() {
    // The branch retypes the first run; main retypes the last and makes it larger.
    let (base, mut branch, mut main, id) = files();
    edit(&mut branch, id, |t| t.replace_range(0, 5, "Howdy"));
    edit(&mut main, id, |t| {
        t.replace_range(12, 17, "earth");
        t.restyle(12, 17, |s| s.font_size += 4.0);
    });
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    let plain = size_of(text(&base, id), "Hello");
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "Howdy brave earth");
        assert!(size_of(t, "brave") > plain, "the middle run keeps its own style");
        assert!(size_of(t, "earth") > plain && size_of(t, "Howdy") == plain);
    }
}

#[test]
fn only_a_run_both_sides_edited_conflicts() {
    // Both retype the middle run; the branch also retypes the first and main the last.
    let (base, mut branch, mut main, id) = files();
    edit(&mut branch, id, |t| {
        t.replace_range(6, 11, "bold");
        t.replace_range(0, 5, "Howdy");
    });
    edit(&mut main, id, |t| {
        t.replace_range(12, 17, "earth");
        t.replace_range(6, 11, "bright");
    });
    let p = plan(&base, &branch, &main).unwrap();
    let keys: Vec<String> = p.conflicts.iter().map(|c| c.key.to_string()).collect();
    assert_eq!(keys, [format!("{id}/kind.run_2")]);
    let (b, m) = p.field_values(&p.conflicts[0].key).unwrap();
    assert_eq!((b, m), (Value::from("“bold”"), Value::from("“bright”")));
    for (pick, middle) in [(Side::Branch, "bold"), (Side::Main, "bright")] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        assert_eq!(text(&doc, id).characters, format!("Howdy {middle} earth"));
    }
}

#[test]
fn text_settings_merge_field_by_field() {
    // The branch centres the text and retypes it; main right-aligns it: only the alignment
    // conflicts, and main's alignment keeps the branch's text.
    let (base, mut branch, mut main, id) = files();
    edit(&mut branch, id, |t| {
        t.align_h = TextAlignH::Center;
        t.replace_range(0, 5, "Howdy");
    });
    edit(&mut main, id, |t| t.align_h = TextAlignH::Right);
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "align_h".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    assert_eq!(text(&doc, id).align_h, TextAlignH::Right);
    assert_eq!(text(&doc, id).characters, "Howdy brave world");
}

/// Random retyping and restyling of `t`.
fn scramble(t: &mut TextData, rng: &mut Rng) {
    for _ in 0..1 + rng.below(3) {
        let n = t.char_count();
        let start = rng.below(n + 1);
        let end = start + rng.below(n - start + 1);
        if rng.chance(0.4) {
            // `e` stands for a newline, so paragraphs are typed and joined too.
            let typed: String = (0..rng.below(4))
                .map(|_| match char::from(b'a' + rng.below(5) as u8) {
                    'e' => '\n',
                    c => c,
                })
                .collect();
            t.replace_range(start, end, &typed);
        } else if rng.chance(0.3) {
            let list = [ListStyle::None, ListStyle::Bulleted, ListStyle::Numbered][rng.below(3)];
            t.set_para_lists(start, end, |pl| pl.list = list);
        } else {
            let size = 10.0 + rng.below(3) as f64;
            t.restyle(start, end.max(start + 1), |s| s.font_size = size);
        }
    }
}

#[test]
fn random_text_edits_merge_without_losing_either_side() {
    // Without conflicts, merged texts are the same both ways and keep both sides' typing (the
    // char count moves by both sides' changes); every way of resolving conflicts gives a valid
    // file.
    let (mut merged, mut conflicted) = (0, 0);
    for seed in 0..300 {
        let mut rng = Rng::new(seed);
        let (base, mut branch, mut main, id) = files();
        edit(&mut branch, id, |t| scramble(t, &mut rng));
        edit(&mut main, id, |t| scramble(t, &mut rng));
        let p = plan(&base, &branch, &main).unwrap();
        if p.conflicts.is_empty() {
            merged += 1;
            let (a, _) = p.merge(&main, Side::Branch, &|_| None).unwrap();
            let (b, _) = p.merge(&branch, Side::Main, &|_| None).unwrap();
            assert_eq!(text(&a, id), text(&b, id), "seed {seed}");
            let count = |d: &Document| text(d, id).char_count() as isize;
            assert_eq!(count(&a) - count(&base), count(&branch) + count(&main) - 2 * count(&base), "seed {seed}");
            continue;
        }
        conflicted += 1;
        for side in [Side::Branch, Side::Main] {
            let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(side)).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            assert!(doc.validate().is_empty(), "seed {seed}");
        }
    }
    assert!(merged > 0 && conflicted > 0, "{merged} merged, {conflicted} in conflict");
}

#[test]
fn base_style_changed_both_ways_conflicts() {
    // Each side sets a different style for chars without a run of their own: on an empty text
    // and on one whose runs cover every char, no run shows it, so the style itself conflicts.
    let covered = |t: &mut TextData| {
        let n = t.char_count();
        t.restyle(0, 5, |s| s.font_size = 30.0);
        t.restyle(5, n, |s| s.font_size = 40.0);
    };
    for prepare in [(|t: &mut TextData| *t = TextData::new("")) as fn(&mut TextData), covered] {
        let (mut base, mut branch, mut main, id) = files();
        for doc in [&mut base, &mut branch, &mut main] {
            edit(doc, id, prepare);
        }
        edit(&mut branch, id, |t| t.style.font_size = 20.0);
        edit(&mut main, id, |t| t.style.font_size = 24.0);
        let p = plan(&base, &branch, &main).unwrap();
        let key = Key::Field(id, Prop::Kind, "style".into());
        assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
        for (pick, size) in [(Side::Branch, 20.0), (Side::Main, 24.0)] {
            let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
            assert_eq!(text(&doc, id).style.font_size, size);
            assert_eq!(text(&doc, id).characters, text(&base, id).characters);
        }
    }
}

/// The list style of the paragraph `word` starts in.
fn list_of(t: &TextData, word: &str) -> ListStyle {
    let at = t.characters.find(word).unwrap();
    t.para_list(t.para_of(t.characters[..at].chars().count())).list
}

#[test]
fn a_paragraphs_list_stays_with_it_when_paragraphs_are_typed_before_it() {
    // Main numbers one paragraph; the branch types a paragraph (or an empty one) before the
    // first. The numbering stays on the paragraph main numbered, and the typed one is plain.
    for (typed, numbered, plain) in [("\n", "B", "A"), ("X\n", "B", "A"), ("\n", "A", "B"), ("X\n", "A", "B")] {
        let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
        edit(&mut branch, id, |t| t.replace_range(0, 0, typed));
        let at = text(&base, id).characters.find(numbered).unwrap();
        edit(&mut main, id, |t| t.set_para_lists(at, at + 1, |pl| pl.list = ListStyle::Numbered));
        let p = plan(&base, &branch, &main).unwrap();
        assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
        for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
            let (doc, _) = p.merge(into, from, &|_| None).unwrap();
            let t = text(&doc, id);
            assert_eq!(t.characters, format!("{typed}A\nB"));
            let lists = (list_of(t, numbered), list_of(t, plain), t.para_list(0).list);
            assert_eq!(lists, (ListStyle::Numbered, ListStyle::None, ListStyle::None), "{typed:?} typed, {numbered} numbered");
        }
    }
}

#[test]
fn a_paragraph_listed_differently_on_both_sides_conflicts() {
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
    edit(&mut branch, id, |t| {
        t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Bulleted);
        t.replace_range(0, 1, "Z");
    });
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    for (pick, list) in [(Side::Branch, ListStyle::Bulleted), (Side::Main, ListStyle::Numbered)] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        let t = text(&doc, id);
        assert_eq!((t.characters.as_str(), list_of(t, "B"), list_of(t, "Z")), ("Z\nB", list, ListStyle::None));
    }
}

#[test]
fn chars_without_a_style_of_their_own_take_the_merged_base_style() {
    // Both sides restyle the whole text, which sets its base style, and the branch also retypes a
    // word: only the base style conflicts, and the side it is resolved for styles every char.
    let (base, mut branch, mut main, id) = files_with(TextData::new("Hello world"));
    let n = text(&base, id).char_count();
    edit(&mut branch, id, |t| {
        t.restyle(0, n, |s| s.font_size = 20.0);
        t.replace_range(0, 5, "Howdy");
    });
    edit(&mut main, id, |t| t.restyle(0, n, |s| s.font_size = 24.0));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "style".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    for (pick, size) in [(Side::Branch, 20.0), (Side::Main, 24.0)] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "Howdy world");
        assert!((0..t.char_count()).all(|i| t.style_at(i).font_size == size), "{pick:?}: every char at {size}");
    }
}

#[test]
fn an_edit_stays_on_the_run_of_a_repeated_word_it_was_made_in() {
    // "very very" with the second word larger: the branch deletes the first word and main resizes
    // the second. The word the branch kept is the larger one, so the edits touch different runs.
    let mut t = TextData::new("very very");
    t.restyle(5, 9, |s| s.font_size = 24.0);
    let (base, mut branch, mut main, id) = files_with(t);
    edit(&mut branch, id, |t| t.replace_range(0, 5, ""));
    edit(&mut main, id, |t| t.restyle(5, 9, |s| s.font_size = 30.0));
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "very");
        assert!((0..4).all(|i| t.style_at(i).font_size == 30.0), "main's size on the word the branch kept");
    }
}

#[test]
fn a_paragraph_change_where_repeated_text_hides_which_paragraph_moved_conflicts() {
    // "Item\nItem": the branch types another "Item" paragraph, which may be the first or the last,
    // and main numbers the second. Which paragraph main numbered is unsure, so review asks.
    let (base, mut branch, mut main, id) = files_with(TextData::new("Item\nItem"));
    edit(&mut branch, id, |t| t.replace_range(0, 0, "Item\n"));
    edit(&mut main, id, |t| t.set_para_lists(5, 9, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    for (pick, numbered) in [(Side::Branch, 0), (Side::Main, 1)] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "Item\nItem\nItem");
        assert_eq!((0..3).filter(|p| t.para_list(*p).list == ListStyle::Numbered).count(), numbered, "{pick:?}");
    }
}

#[test]
fn a_paragraph_retyped_where_another_was_typed_before_it_conflicts() {
    // The branch types "X" before "B" and retypes "B" as "Z"; main numbers "B". No char of "B" is
    // kept, so whether "X" or "Z" took its place is unsure, and review asks.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
    edit(&mut branch, id, |t| t.replace_range(2, 3, "X\nZ"));
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nX\nZ");
    assert!((0..3).all(|p| t.para_list(p).list == ListStyle::None), "the branch's lists");
}

#[test]
fn a_paragraph_retyped_where_another_was_typed_after_it_conflicts() {
    // The branch retypes "B" as "Z" and types "X" after it; main numbers "B". Only B's closing
    // newline is kept, so whether "Z" or "X" took its place is unsure, and review asks.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC"));
    edit(&mut branch, id, |t| t.replace_range(2, 3, "Z\nX"));
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nZ\nX\nC");
    assert!((0..4).all(|p| t.para_list(p).list == ListStyle::None), "the branch's lists");
}

#[test]
fn a_paragraphs_wrap_style_and_list_merge_apart() {
    // "B" is pretty on its own. The branch numbers "B"; main balances the whole text, which leaves
    // B's list alone: B ends numbered and balanced.
    let mut t = TextData::new("A\nB");
    t.set_para_wrap_styles(2, 3, WrapStyle::Pretty);
    let (base, mut branch, mut main, id) = files_with(t);
    edit(&mut branch, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    edit(&mut main, id, |t| t.set_wrap_style(WrapStyle::Balance));
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!((list_of(t, "B"), t.para_wrap_style(0), t.para_wrap_style(1)), (ListStyle::Numbered, WrapStyle::Balance, WrapStyle::Balance));
    }
}

#[test]
fn a_paragraphs_wrap_style_merges_with_the_texts() {
    // "B" balances its lines on its own. The branch makes "B" pretty; main sets the whole text to
    // balance, which clears B's own style but leaves B balanced: only the branch changed B.
    let mut t = TextData::new("A\nB");
    t.set_para_wrap_styles(2, 3, WrapStyle::Balance);
    let (base, mut branch, mut main, id) = files_with(t);
    edit(&mut branch, id, |t| t.set_para_wrap_styles(2, 3, WrapStyle::Pretty));
    edit(&mut main, id, |t| t.set_wrap_style(WrapStyle::Balance));
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!((t.para_wrap_style(0), t.para_wrap_style(1)), (WrapStyle::Balance, WrapStyle::Pretty));
    }
}

#[test]
fn the_texts_wrap_style_set_both_ways_conflicts_once() {
    // Both sides set the whole text's wrap style: only the text's `wrap_style` conflicts, and
    // every paragraph shows the side it is resolved for.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
    edit(&mut branch, id, |t| t.set_wrap_style(WrapStyle::Pretty));
    edit(&mut main, id, |t| t.set_wrap_style(WrapStyle::Balance));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "wrap_style".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    for (pick, wrap) in [(Side::Branch, WrapStyle::Pretty), (Side::Main, WrapStyle::Balance)] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        let t = text(&doc, id);
        assert!((0..2).all(|p| t.para_wrap_style(p) == wrap), "{pick:?}");
    }
}

#[test]
fn a_list_for_all_paragraphs_still_merges_paragraph_by_paragraph() {
    // "A" numbered, "B" plain: the branch numbers B, so one list holds every paragraph; main
    // bullets A. Each side changed a different paragraph, so both changes are kept.
    let mut t = TextData::new("A\nB");
    t.set_para_lists(0, 1, |pl| pl.list = ListStyle::Numbered);
    let (base, mut branch, mut main, id) = files_with(t);
    edit(&mut branch, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    assert!(text(&branch, id).paragraphs.is_empty(), "one list for all");
    edit(&mut main, id, |t| t.set_para_lists(0, 1, |pl| pl.list = ListStyle::Bulleted));
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!((list_of(t, "A"), list_of(t, "B")), (ListStyle::Bulleted, ListStyle::Numbered));
    }
}

#[test]
fn a_paragraph_both_sides_typed_alike_but_listed_differently_conflicts() {
    // Both append a paragraph "C"; the branch bullets it and main numbers it.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
    for (doc, list) in [(&mut branch, ListStyle::Bulleted), (&mut main, ListStyle::Numbered)] {
        edit(doc, id, |t| {
            t.replace_range(3, 3, "\nC");
            t.set_para_lists(4, 5, |pl| pl.list = list);
        });
    }
    let p = plan(&base, &branch, &main).unwrap();
    assert_eq!(p.conflicts.len(), 1, "{:?}", p.conflicts);
    let (b, m) = p.field_values(&p.conflicts[0].key).unwrap();
    assert_ne!(b, m);
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    for (pick, list) in [(Side::Branch, ListStyle::Bulleted), (Side::Main, ListStyle::Numbered)] {
        let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(pick)).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "A\nB\nC");
        assert_eq!((list_of(t, "A"), list_of(t, "B"), list_of(t, "C")), (ListStyle::None, ListStyle::None, list));
    }
}

#[test]
fn a_paragraph_both_sides_typed_alike_merges_its_list_and_wrap_style_apart() {
    // Both append a paragraph "C"; the branch numbers it and main makes it pretty.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB"));
    edit(&mut branch, id, |t| {
        t.replace_range(3, 3, "\nC");
        t.set_para_lists(4, 5, |pl| pl.list = ListStyle::Numbered);
    });
    edit(&mut main, id, |t| {
        t.replace_range(3, 3, "\nC");
        t.set_para_wrap_styles(4, 5, WrapStyle::Pretty);
    });
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!(t.characters, "A\nB\nC");
        assert_eq!((list_of(t, "C"), t.para_wrap_style(2)), (ListStyle::Numbered, WrapStyle::Pretty));
        assert_ne!(t.para_wrap_style(1), WrapStyle::Pretty, "only C is pretty");
    }
}

#[test]
fn a_paragraph_one_side_deleted_and_the_other_listed_conflicts() {
    // The branch deletes "B"; main numbers it. Review asks whether B goes or stays numbered.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC"));
    edit(&mut branch, id, |t| t.replace_range(2, 4, ""));
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    assert_eq!(p.field_values(&key).unwrap().0, Value::from("deleted"));
    assert!(p.merge(&main, Side::Branch, &|_| None).is_err(), "unresolved");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    assert_eq!(text(&doc, id).characters, "A\nC");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nB\nC");
    assert_eq!((list_of(t, "A"), list_of(t, "B"), list_of(t, "C")), (ListStyle::None, ListStyle::Numbered, ListStyle::None));
}

#[test]
fn keeping_a_paragraph_one_side_deleted_keeps_that_sides_other_edits() {
    // The branch retypes "A" as "X" and deletes "B"; main numbers B. Keeping B keeps X too.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC"));
    edit(&mut branch, id, |t| {
        t.replace_range(2, 4, "");
        t.replace_range(0, 1, "X");
    });
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    assert_eq!(text(&doc, id).characters, "X\nC");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!((t.characters.as_str(), list_of(t, "B"), list_of(t, "X")), ("X\nB\nC", ListStyle::Numbered, ListStyle::None));
}

#[test]
fn paragraphs_one_edit_deleted_together_are_one_choice() {
    // The branch deletes "B" and "C" in one edit; main numbers both. One choice decides both.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC\nD"));
    edit(&mut branch, id, |t| t.replace_range(2, 6, ""));
    edit(&mut main, id, |t| t.set_para_lists(2, 5, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    assert_eq!(p.conflicts.len(), 1, "{:?}", p.conflicts);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    assert_eq!(text(&doc, id).characters, "A\nD");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nB\nC\nD");
    let lists = [list_of(t, "A"), list_of(t, "B"), list_of(t, "C"), list_of(t, "D")];
    assert_eq!(lists, [ListStyle::None, ListStyle::Numbered, ListStyle::Numbered, ListStyle::None]);
}

#[test]
fn paragraphs_deleted_by_edits_that_share_one_are_one_choice() {
    // The branch deletes "\nB\n" and "t\nD\n" apart, both running into "Cat"; main numbers B,
    // Cat and D. One choice, under B's key, decides all three.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nCat\nD\nE"));
    edit(&mut branch, id, |t| {
        t.replace_range(6, 10, "");
        t.replace_range(1, 4, "");
    });
    edit(&mut main, id, |t| t.set_para_lists(2, 9, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    let pick = |side: Side| {
        let key = &key;
        move |k: &Key| (k == key).then_some(side)
    };
    let (doc, _) = p.merge(&main, Side::Branch, &pick(Side::Branch)).unwrap();
    assert_eq!(text(&doc, id).characters, "ACaE");
    let (doc, _) = p.merge(&main, Side::Branch, &pick(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nB\nCat\nD\nE");
    let lists = [list_of(t, "A"), list_of(t, "B"), list_of(t, "Cat"), list_of(t, "D"), list_of(t, "E")];
    assert_eq!(lists, [ListStyle::None, ListStyle::Numbered, ListStyle::Numbered, ListStyle::Numbered, ListStyle::None]);
}

#[test]
fn a_paragraph_both_sides_typed_alike_merges_against_the_one_it_was_typed_in() {
    // "B" is numbered, so a paragraph typed after it starts numbered. Both append "C"; the branch
    // takes C out of the list and main makes it pretty: C ends plain and pretty.
    let mut t = TextData::new("A\nB");
    t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered);
    let (base, mut branch, mut main, id) = files_with(t);
    edit(&mut branch, id, |t| {
        t.replace_range(3, 3, "\nC");
        t.set_para_lists(4, 5, |pl| pl.list = ListStyle::None);
    });
    edit(&mut main, id, |t| {
        t.replace_range(3, 3, "\nC");
        t.set_para_wrap_styles(4, 5, WrapStyle::Pretty);
    });
    assert_eq!(list_of(text(&main, id), "C"), ListStyle::Numbered, "typed C copies B's list");
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    for (into, from) in [(&main, Side::Branch), (&branch, Side::Main)] {
        let (doc, _) = p.merge(into, from, &|_| None).unwrap();
        let t = text(&doc, id);
        assert_eq!((list_of(t, "B"), list_of(t, "C"), t.para_wrap_style(2)), (ListStyle::Numbered, ListStyle::None, WrapStyle::Pretty));
    }
}

#[test]
fn a_deleted_paragraphs_choice_holds_where_its_run_conflicts_too() {
    // The branch retypes "A" as "X" and deletes "B"; main retypes A as "Y", numbers B and makes
    // it larger. The run
    // and B are two choices, and B's holds whichever side the run takes.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC"));
    edit(&mut branch, id, |t| {
        t.replace_range(2, 4, "");
        t.replace_range(0, 1, "X");
    });
    edit(&mut main, id, |t| {
        t.replace_range(0, 1, "Y");
        t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered);
        t.restyle(2, 3, |s| s.font_size *= 2.0);
    });
    let p = plan(&base, &branch, &main).unwrap();
    let (run, para) = (Key::Field(id, Prop::Kind, "run_1".into()), Key::Field(id, Prop::Kind, "paragraph_2".into()));
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&run, &para]);
    let picks = |r: Side, b: Side| {
        let para = &para;
        move |k: &Key| Some(if k == para { b } else { r })
    };
    let plain = size_of(text(&base, id), "B");
    for (r, a) in [(Side::Branch, "X"), (Side::Main, "Y")] {
        let (doc, _) = p.merge(&main, Side::Branch, &picks(r, Side::Main)).unwrap();
        let t = text(&doc, id);
        assert_eq!((t.characters.clone(), list_of(t, "B"), list_of(t, a)), (format!("{a}\nB\nC"), ListStyle::Numbered, ListStyle::None));
        assert_eq!(size_of(t, "B") > plain, r == Side::Main, "B keeps the style of the run's side");
        let (doc, _) = p.merge(&main, Side::Branch, &picks(r, Side::Branch)).unwrap();
        assert_eq!(text(&doc, id).characters, format!("{a}\nC"));
    }
}

#[test]
fn keeping_a_deleted_paragraph_keeps_it_before_the_same_edits_restyle() {
    // The branch deletes "B" and makes "C" larger, one edit; main numbers B. Keeping B puts it
    // back before C, which stays larger.
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nC"));
    edit(&mut branch, id, |t| {
        t.replace_range(2, 4, "");
        t.restyle(2, 3, |s| s.font_size *= 2.0);
    });
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    let plain = size_of(text(&base, id), "C");
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!((t.characters.as_str(), list_of(t, "B")), ("A\nB\nC", ListStyle::Numbered));
    assert!(size_of(t, "C") > plain && size_of(t, "B") == plain);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    let t = text(&doc, id);
    assert_eq!(t.characters, "A\nC");
    assert!(size_of(t, "C") > plain);
}

#[test]
fn keeping_a_deleted_paragraph_keeps_it_before_the_same_edits_retyping() {
    // The branch deletes "B" and retypes the "C" of "Cat" as "Z", one edit; main numbers B. Keeping
    // B puts it back before "Zat".
    let (base, mut branch, mut main, id) = files_with(TextData::new("A\nB\nCat"));
    edit(&mut branch, id, |t| {
        t.replace_range(2, 4, "");
        t.replace_range(2, 3, "Z");
    });
    edit(&mut main, id, |t| t.set_para_lists(2, 3, |pl| pl.list = ListStyle::Numbered));
    let p = plan(&base, &branch, &main).unwrap();
    let key = Key::Field(id, Prop::Kind, "paragraph_2".into());
    assert_eq!(p.conflicts.iter().map(|c| &c.key).collect::<Vec<_>>(), [&key]);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Main)).unwrap();
    let t = text(&doc, id);
    assert_eq!((t.characters.as_str(), list_of(t, "B"), list_of(t, "Zat")), ("A\nB\nZat", ListStyle::Numbered, ListStyle::None));
    let (doc, _) = p.merge(&main, Side::Branch, &|_| Some(Side::Branch)).unwrap();
    assert_eq!(text(&doc, id).characters, "A\nZat");
}

#[test]
fn a_one_char_edit_in_a_text_of_many_paragraphs_merges() {
    // Each paragraph used to rescan the whole text for every edit: billions of steps here.
    let (base, mut branch, mut main, id) = files_with(TextData::new(vec!["ab"; 50_000].join("\n")));
    edit(&mut branch, id, |t| t.replace_range(0, 1, "x"));
    edit(&mut main, id, |t| t.align_h = TextAlignH::Center);
    let p = plan(&base, &branch, &main).unwrap();
    assert!(p.conflicts.is_empty(), "{:?}", p.conflicts);
    let (doc, _) = p.merge(&main, Side::Branch, &|_| None).unwrap();
    let t = text(&doc, id);
    assert!(t.characters.starts_with("xb\nab") && t.align_h == TextAlignH::Center);
}
