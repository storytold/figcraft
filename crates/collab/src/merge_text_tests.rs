//! A text layer changed on both sides merges run by run: edits to different styled runs are all
//! kept, and only a run both sides edited conflicts.

use figcraft_doc::{Document, NodeId, NodeKind, TextAlignH, TextData};
use serde_json::Value;

use crate::change::Prop;
use crate::merge::{Key, Side, plan};
use crate::sim::Rng;

/// A file with one text "Hello brave world" whose "brave" is larger (three runs), a branch of it
/// and main.
fn files() -> (Document, Document, Document, NodeId) {
    let mut base = Document::new("File");
    let page = base.first_page().unwrap();
    let mut t = TextData::new("Hello brave world");
    t.restyle(6, 11, |s| s.font_size *= 2.0);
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
        if rng.chance(0.5) {
            let typed: String = (0..rng.below(4)).map(|_| char::from(b'a' + rng.below(4) as u8)).collect();
            t.replace_range(start, end, &typed);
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
