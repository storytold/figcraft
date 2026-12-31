//! Chinese, Japanese, Korean, Bengali and Thai text in the UI. egui's own fonts and Inter have no glyphs
//! for them, so the UI adds a face per script it needs: the UI language's, the scripts in the open file's names
//! and comments, the language picker's and typed text. Desktop finds them among the installed
//! fonts (the system font scan), only once one is needed, so English users load none; the web
//! build has only the CJK faces built in from craft-fonts (`FIGCRAFT_EMBED_CJK`), else none (no
//! Bengali or Thai face is built in, so the web leaves them out).

use std::sync::Arc;

use egui::FontData;
use figcraft_text::Face;

pub const KANA: u8 = 1;
pub const HANGUL: u8 = 2;
/// Han characters (and CJK punctuation and full-width forms).
pub const HAN: u8 = 4;
/// Bengali script.
pub const BENGALI: u8 = 8;
/// Thai script.
pub const THAI: u8 = 16;
/// Colour emoji (not a script, but found and loaded the same way: Apple Color Emoji is ~180 MB).
pub const EMOJI: u8 = 32;
/// Every script bit: nothing more to look for once all have a face.
pub const ALL: u8 = KANA | HANGUL | HAN | BENGALI | THAI | EMOJI;

/// Bengali faces: cross-platform, Windows, macOS, then Linux names.
const BENGALI_FONTS: &[&str] = &["Noto Sans Bengali", "Nirmala UI", "Bangla Sangam MN", "Kalpurush", "SolaimanLipi"];

/// Thai faces: cross-platform, Windows, macOS, then Linux names.
const THAI_FONTS: &[&str] =
    &["Noto Sans Thai", "Leelawadee UI", "Tahoma", "Sukhumvit Set", "Thonburi", "Ayuthaya", "Sarabun", "Loma", "Garuda", "Waree"];

/// Japanese faces, the built-in one first: Windows, macOS, then Linux names.
const JAPANESE: &[&str] = &[
    "BIZ UDPGothic",
    "Yu Gothic UI",
    "Yu Gothic",
    "Meiryo UI",
    "Meiryo",
    "MS UI Gothic",
    "Hiragino Sans",
    "Hiragino Kaku Gothic ProN",
    "Noto Sans CJK JP",
    "Noto Sans JP",
    "Source Han Sans JP",
    "IPAexGothic",
    "IPAPGothic",
    "TakaoPGothic",
];
const KOREAN: &[&str] =
    &["Malgun Gothic", "Apple SD Gothic Neo", "Noto Sans CJK KR", "Noto Sans KR", "Source Han Sans KR", "NanumGothic", "NanumBarunGothic", "UnDotum"];
const CHINESE: &[&str] = &[
    "Noto Sans CJK SC",
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "PingFang SC",
    "Hiragino Sans GB",
    "Heiti SC",
    "Noto Sans SC",
    "Source Han Sans SC",
    "WenQuanYi Micro Hei",
    "WenQuanYi Zen Hei",
    "Droid Sans Fallback",
];
/// Traditional Chinese (Taiwan) faces, an installed Noto Sans CJK TC first, then Windows, macOS
/// and Linux names. Nothing is bundled: the desktop finds one of these among the installed fonts.
const TRADITIONAL_CHINESE: &[&str] = &[
    "Noto Sans CJK TC",
    "Microsoft JhengHei UI",
    "Microsoft JhengHei",
    "PingFang TC",
    "Heiti TC",
    "Noto Sans TC",
    "Source Han Sans TC",
    "LiHei Pro",
    "Apple LiGothic",
    "MingLiU",
    "PMingLiU",
];

/// The CJK, Bengali and Thai scripts in `s`, and whether it has emoji.
pub fn scripts(s: &str) -> u8 {
    s.chars().fold(0, |m, c| {
        m | match u32::from(c) {
            0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => KANA,
            0x1100..=0x11FF | 0x3130..=0x318F | 0xA960..=0xA97F | 0xAC00..=0xD7FF | 0xFFA0..=0xFFDC => HANGUL,
            0x3000..=0x303F | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF01..=0xFF65 | 0x20000..=0x3FFFF => HAN,
            0x0980..=0x09FF => BENGALI,
            0x0E00..=0x0E7F => THAI,
            0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x1F1E6..=0x1FAFF => EMOJI,
            _ => 0,
        }
    })
}

/// The scripts a UI language (a catalog code) is written in.
pub fn language(code: &str) -> u8 {
    match code.split('-').next() {
        Some("ja") => KANA | HAN,
        Some("ko") => HANGUL,
        Some("zh") => HAN,
        Some("bn") => BENGALI,
        Some("th") => THAI,
        _ => 0,
    }
}

/// Whether `code` is Traditional Chinese: `zh-Hant`, or `zh` with a Taiwan, Hong Kong or Macau
/// region and no explicit `Hans` (`zh-TW`, `zh-HK`, `zh-MO`, `zh-Hant-TW`). `zh-Hans-TW` is
/// Simplified.
pub fn traditional(code: &str) -> bool {
    let tag = code.trim().split(['.', '@']).next().unwrap_or("").replace('_', "-");
    let base = tag.split('-').next().unwrap_or("");
    let has = |subtags: &[&str]| tag.split('-').skip(1).any(|t| subtags.iter().any(|s| s.eq_ignore_ascii_case(t)));
    base.eq_ignore_ascii_case("zh") && (has(&["Hant"]) || (!has(&["Hans"]) && has(&["TW", "HK", "MO"])))
}

/// Whether the UI can draw language `code`: always on desktop (a system face is found when it's
/// needed; tofu at worst), on the web only with built-in faces for its scripts (Georgian: craft-fonts'
/// Noto Sans Georgian). The language picker and the system language skip a language it can't.
pub fn can_show(code: &str) -> bool {
    shows(code, cfg!(target_arch = "wasm32"))
}

/// Whether `faces` (family, style pairs) holds `family`'s Regular face.
fn embedded_in<'a>(family: &str, faces: impl IntoIterator<Item = (&'a str, &'a str)>) -> bool {
    faces.into_iter().any(|(f, style)| f == family && style == "Regular")
}

/// Whether the build embeds `family`'s Regular face from craft-fonts, the test [`shows`] uses
/// for the Arabic-script faces: a browser-local font is not installed as a fallback on the web.
fn embedded(family: &str) -> bool {
    embedded_in(family, figcraft_text::CRAFT_FONTS.iter().map(|f| (f.family, f.style)))
}

/// [`can_show`] in a desktop or (`web`) a web build.
fn shows(code: &str, web: bool) -> bool {
    if !web {
        return true;
    }
    if code.split('-').next() == Some("ka") {
        return figcraft_text::face_with_char('ა', &["Noto Sans Georgian"]).is_some();
    }
    if code.split('-').next().is_some_and(|b| b == "ar" || b == "fa") {
        // Web cannot borrow the desktop's Arabic faces, and the shared font database can hold a
        // browser-local face the web UI never installs as a fallback; only the face embedded in
        // the build (what `theme::install_fonts` adds) lets the web draw Arabic script. Persian
        // (فارسی) is written in the same script and uses the same face.
        return embedded("Noto Sans Arabic");
    }
    if code.split(['-', '_']).next().is_some_and(|b| b.eq_ignore_ascii_case("he") || b.eq_ignore_ascii_case("iw")) {
        // Desktop draws Hebrew with a system face (or bundled craft-fonts); the web leaves it out
        // unless Noto Sans Hebrew is embedded (FIGCRAFT_EMBED_SCRIPTS=Hebr).
        return figcraft_text::face_with_char('א', &["Noto Sans Hebrew"]).is_some();
    }
    if code.split('-').next() == Some("ta") {
        // Desktop draws Tamil with a system face (#2018); the web has none until craft-fonts
        // carries Noto Sans Tamil.
        return figcraft_text::face_with_char('த', &["Noto Sans Tamil"]).is_some();
    }
    if code.split('-').next() == Some("hi") {
        // Desktop draws Hindi with an installed Devanagari face (#2014); the web has one only when
        // Noto Sans Devanagari is embedded (FIGCRAFT_EMBED_SCRIPTS=Deva).
        return figcraft_text::face_with_char('ह', &["Noto Sans Devanagari"]).is_some();
    }
    let need = language(code);
    need == 0 || samples(need, 0, traditional(code)).iter().all(|(c, families)| figcraft_text::face_with_char(*c, families).is_some())
}

/// A character standing for each script in `need`, with the families to look for it in, the UI
/// language's script (`ui`, see [`language`]) first. Han reads as Chinese (a simplified character,
/// Simplified or Traditional Chinese faces first as the UI language says) in a Chinese UI, and
/// without kana in a UI that isn't Japanese or Korean; else a Japanese or Korean face draws it.
fn samples(need: u8, ui: u8, hant: bool) -> Vec<(char, Vec<&'static str>)> {
    let chinese = need & HAN != 0 && (ui == HAN || (ui == 0 && need & KANA == 0));
    let han: (char, Vec<&str>) = match (chinese, hant, ui) {
        (true, true, _) => ('們', [TRADITIONAL_CHINESE, JAPANESE, KOREAN].concat()),
        (true, false, _) => ('们', [CHINESE, JAPANESE, KOREAN].concat()),
        (false, _, HANGUL) => ('漢', [KOREAN, JAPANESE, CHINESE].concat()),
        (false, _, _) => ('漢', [JAPANESE, KOREAN, CHINESE].concat()),
    };
    let mut v = vec![
        (KANA, ('あ', JAPANESE.to_vec())),
        (HAN, han),
        (HANGUL, ('한', KOREAN.to_vec())),
        (BENGALI, ('অ', BENGALI_FONTS.to_vec())),
        (THAI, ('ก', THAI_FONTS.to_vec())),
    ];
    match ui {
        HANGUL => v.swap(0, 2),
        HAN => v.swap(0, 1),
        BENGALI | THAI => {
            if let Some(pos) = v.iter().position(|(bit, _)| *bit == ui) {
                let item = v.remove(pos);
                v.insert(0, item);
            }
        }
        _ => {}
    }
    v.into_iter().filter(|(bit, _)| need & bit != 0).map(|(_, s)| s).collect()
}

/// Faces (built-in or installed) drawing the scripts in `need` that `have` (the UI's other fonts)
/// lacks, in fallback order: one per script, unless an earlier one draws it too. Only the families
/// tried are read from disk.
pub fn faces(need: u8, lang: &str, have: &dyn Fn(char) -> bool) -> Vec<Arc<Face>> {
    let mut out: Vec<Arc<Face>> = Vec::new();
    for (c, families) in samples(need, language(lang), traditional(lang)) {
        if have(c) || out.iter().any(|f| f.has_char(c)) {
            continue;
        }
        if let Some(face) = figcraft_text::face_with_char(c, &families) {
            out.push(face);
        }
    }
    out
}

/// How much larger than the UI's text size its Chinese, Japanese and Korean glyphs draw: one
/// pixel more at the 11 px body text. Ideographs pack many strokes into the same em as a Latin
/// letter, so at 10-11 px their thin strokes read faint, most of all dark on light (#936). The
/// Latin text keeps its size.
const CJK_UI_SCALE: f32 = 12.0 / 11.0;

/// `data`, a UI fallback face of `family`, drawn larger when it is a Chinese, Japanese or Korean
/// face ([`CJK_UI_SCALE`]).
pub fn ui_font(family: &str, mut data: FontData) -> FontData {
    if [JAPANESE, KOREAN, CHINESE, TRADITIONAL_CHINESE].iter().any(|l| l.contains(&family)) {
        data.tweak.scale *= CJK_UI_SCALE;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each script is found in text and tied to its UI language code.
    #[test]
    fn scripts_and_languages() {
        assert_eq!(scripts("Frame 1"), 0);
        assert_eq!(scripts("ボタン"), KANA);
        assert_eq!(scripts("버튼"), HANGUL);
        assert_eq!(scripts("按钮"), HAN);
        assert_eq!(scripts("বাংলা"), BENGALI);
        assert_eq!(scripts("หน้าแรก"), THAI);
        assert_eq!(language("th"), THAI);
        assert_eq!(scripts("日本語のレイヤー（1）"), KANA | HAN);
        assert_eq!(language("ja"), KANA | HAN);
        assert_eq!(language("ko"), HANGUL);
        assert_eq!(language("zh-Hant"), HAN);
        assert_eq!(language("zh-Hans"), HAN);
        assert!(traditional("zh-Hant") && traditional("zh-TW") && traditional("zh-HK") && traditional("zh-MO"));
        assert!(traditional("zh-Hant-HK") && traditional("zh_TW.UTF-8"));
        assert!(!traditional("zh-Hans") && !traditional("zh-CN") && !traditional("zh-Hans-TW") && !traditional("zh") && !traditional("ja"));
        assert_eq!(language("bn"), BENGALI);
        assert_eq!(language("fr"), 0);
        assert!(["en", "es", "es-419", "fr", "de", "pt-BR", "tr", "id", "vi", "bs"].iter().all(|c| can_show(c)));
    }

    #[test]
    fn the_web_offers_georgian_only_with_its_face() {
        assert!(shows("ka", false), "desktop always lists Georgian");
        let face = figcraft_text::face_with_char('ა', &["Noto Sans Georgian"]).is_some();
        assert_eq!(shows("ka", true), face);
        assert_eq!(shows("ka-GE", true), face);
        assert!(shows("en", true) && shows("tr", true));
    }

    #[test]
    fn only_an_embedded_regular_face_counts_on_the_web() {
        assert!(embedded_in("Noto Sans Arabic", [("Noto Sans Arabic", "Regular")]));
        assert!(!embedded_in("Noto Sans Arabic", [("Noto Sans Arabic", "Bold")]));
        assert!(!embedded_in("Noto Sans Arabic", [("Noto Sans Hebrew", "Regular")]));
        let none: [(&str, &str); 0] = [];
        assert!(!embedded_in("Noto Sans Arabic", none));
    }

    #[test]
    fn the_web_offers_arabic_only_with_its_face() {
        assert!(shows("ar", false));
        let face = embedded("Noto Sans Arabic");
        assert_eq!(shows("ar", true), face);
        assert_eq!(shows("ar-SA", true), face);
    }

    #[test]
    fn the_web_offers_persian_only_with_its_face() {
        assert!(shows("fa", false), "desktop always lists Persian");
        let face = embedded("Noto Sans Arabic");
        assert_eq!(shows("fa", true), face);
        assert_eq!(shows("fa-IR", true), face);
    }

    #[test]
    fn the_web_offers_hebrew_only_with_its_face() {
        assert!(shows("he", false), "desktop always lists Hebrew");
        let face = figcraft_text::face_with_char('א', &["Noto Sans Hebrew"]).is_some();
        assert_eq!(shows("he", true), face);
        assert_eq!(shows("he-IL", true), face);
        assert_eq!(shows("iw-IL", true), face);
    }

    #[test]
    fn the_web_offers_tamil_only_with_its_face() {
        assert!(shows("ta", false), "desktop always lists Tamil");
        let face = figcraft_text::face_with_char('த', &["Noto Sans Tamil"]).is_some();
        assert_eq!(shows("ta", true), face);
        assert_eq!(shows("ta-IN", true), face);
    }

    #[test]
    fn the_web_offers_hindi_only_with_its_face() {
        assert!(shows("hi", false), "desktop always lists Hindi");
        let face = figcraft_text::face_with_char('ह', &["Noto Sans Devanagari"]).is_some();
        assert_eq!(shows("hi", true), face);
        assert_eq!(shows("hi-IN", true), face);
    }

    /// The UI language's script leads the fallback order; the others follow.
    #[test]
    fn the_ui_language_script_comes_first() {
        let order = |need, ui| samples(need, ui, false).into_iter().map(|(c, _)| c).collect::<String>();
        let first_face = |need, ui| samples(need, ui, false).first().and_then(|(_, f)| f.first()).copied();
        assert_eq!(order(KANA | HAN | HANGUL, 0), "あ漢한");
        assert_eq!(order(KANA | HAN | HANGUL | BENGALI, language("bn")), "অあ漢한");
        assert_eq!(order(KANA | HAN | HANGUL, KANA | HAN), "あ漢한");
        assert_eq!(order(KANA | HAN | HANGUL, HANGUL), "한漢あ");
        assert_eq!(order(HANGUL, 0), "한");
        assert_eq!(order(THAI, 0), "ก");
        assert_eq!(order(THAI | KANA, language("th")), "กあ");
        // A Korean UI draws Hangul in a Korean face before the Thai or Bengali ones.
        assert_eq!(order(KANA | HAN | HANGUL | BENGALI | THAI, HANGUL), "한漢あঅก");
        // Han without kana outside a Japanese or Korean UI reads as Chinese.
        assert_eq!(order(HAN, 0), "们");
        assert_eq!(first_face(HAN, 0), Some("Noto Sans CJK SC"));
        assert_eq!(first_face(HAN, HANGUL), Some("Malgun Gothic"));
        // A Chinese UI draws Han in a Chinese face first, Japanese names in it too.
        assert_eq!(order(KANA | HAN | HANGUL, HAN), "们あ한");
        assert_eq!(order(KANA | HAN, language("zh-Hans")), "们あ");
        assert!(["Microsoft YaHei UI", "PingFang SC", "Noto Sans CJK SC"].iter().all(|f| samples(HAN, HAN, false)[0].1[..4].contains(f)));
        // Traditional Chinese puts an installed Noto Sans CJK TC, then Taiwan's faces, first.
        let order_hant = |need, ui| samples(need, ui, true).into_iter().map(|(c, _)| c).collect::<String>();
        assert_eq!(order_hant(KANA | HAN, language("zh-Hant")), "們あ");
        assert_eq!(first_face(HAN, HAN), Some("Noto Sans CJK SC"));
        let hant = samples(HAN, language("zh-Hant"), true);
        assert_eq!(hant[0].0, '們');
        assert_eq!(hant[0].1[0], "Noto Sans CJK TC");
        assert!(["Microsoft JhengHei UI", "PingFang TC", "Noto Sans CJK TC"].iter().all(|f| hant[0].1.contains(f)));
        assert!(faces(0, "en", &|_| false).is_empty());
        assert!(faces(KANA | HANGUL | HAN | BENGALI, "ja", &|_| true).is_empty(), "nothing is looked up for scripts the UI draws");
    }
}
