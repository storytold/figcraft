//! Chinese text in a font without ideographs (#1223): a span's ideographs come from one fallback
//! face, not each from the first fallback that has it. Checked with stand-in faces, so it runs on
//! any machine whatever fonts it has.

use crate::layout::{ideograph_face, ideograph_faces};

fn has(f: &&str, c: char) -> bool {
    f.contains(c)
}

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

#[test]
fn a_spans_ideographs_take_the_fallback_that_has_them_all() {
    let latin = "0123456789 ";
    // A Japanese face (first, as on macOS) has 灯 and 置 but not the simplified 组 and 设.
    let fallbacks = ["灯置", "灯组设置"];
    assert_eq!(ideograph_face(&chars("灯组 1"), &latin, &fallbacks, has), Some(1));
    assert_eq!(ideograph_face(&chars("设置"), &latin, &fallbacks, has), Some(1));
    // As good: the earlier one keeps its place.
    assert_eq!(ideograph_face(&chars("灯置"), &latin, &fallbacks, has), Some(0));
}

#[test]
fn without_a_face_for_them_all_the_one_with_most_comes_first() {
    let fallbacks = ["灯", "组设", "灯"];
    assert_eq!(ideograph_face(&chars("灯组设"), &"", &fallbacks, has), Some(1));
}

#[test]
fn text_its_own_face_draws_keeps_the_fallback_order() {
    let fallbacks = ["灯置", "灯组设置"];
    // The own face has the ideographs, or there are none, or no fallback has any.
    assert_eq!(ideograph_face(&chars("灯组"), &"灯组", &fallbacks, has), None);
    assert_eq!(ideograph_face(&chars("Settings ⌖"), &"", &fallbacks, has), None);
    assert_eq!(ideograph_face(&chars("灯组"), &"", &["ABC"], has), None);
}

#[test]
fn japanese_text_keeps_the_fallback_order_despite_a_chinese_only_character() {
    // A Japanese face first; a Chinese face that also has the simplified 设.
    let fallbacks = ["日本語設定", "日本語设定"];
    assert_eq!(ideograph_face(&chars("日本語の设定"), &"", &fallbacks, has), None);
    // Without kana the same ideographs are taken as Chinese.
    assert_eq!(ideograph_face(&chars("日本语设定"), &"", &fallbacks, has), Some(1));
}

#[test]
fn each_run_of_cjk_text_in_a_span_takes_its_own_fallback() {
    let fallbacks = ["日本語設定", "日本語设定置组"];
    // A Japanese sentence keeps the order; the Chinese label after it, in the same style, doesn't.
    let picked = ideograph_faces(&chars("日本語の设定\n设置 1"), &"", &fallbacks, has);
    let moved: Vec<usize> = (0..picked.len()).filter(|&i| picked[i].is_some()).collect();
    assert_eq!(moved, [7, 8]);
    // Ideographs-only runs split by Latin decide alone: 日本語 has all it needs in the first face.
    let picked = ideograph_faces(&chars("日本語 OK 灯组"), &"", &["日本語灯", "灯组"], has);
    assert!(picked[..3].iter().all(Option::is_none) && picked[7..].iter().all(|&f| f == Some(1)));
}

#[test]
fn text_alternating_cjk_and_latin_gets_a_face_for_every_char() {
    // Every other char starts a run: each still gets its own entry, in one pass.
    let text: Vec<char> = "组a".chars().cycle().take(200_000).collect();
    let picked = ideograph_faces(&text, &"a", &["灯", "组"], has);
    assert_eq!(picked.len(), text.len());
    assert!(picked.iter().step_by(2).all(|&f| f == Some(1)) && picked.iter().skip(1).step_by(2).all(Option::is_none));
}

#[test]
fn a_full_stop_ends_a_run_so_sentences_of_two_languages_decide_alone() {
    let fallbacks = ["日本語設定", "日本語设定置"];
    let picked = ideograph_faces(&chars("日本語の設定。设置"), &"", &fallbacks, has);
    assert!(picked[..7].iter().all(Option::is_none) && picked[7..].iter().all(|&f| f == Some(1)));
}
