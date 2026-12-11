//! A family is found however a design names it (#1292): fonts name a family by its typographic
//! name ("Economia", style "Medium") and by a legacy name per weight ("Economia Medium", style
//! "Regular"), and fonts without typographic names are installed under the legacy ones only. A
//! design (an imported file, a paste) may use either, or spell the family with other spaces or
//! case; the picker lists what is installed. Synthetic family names only, over pending entries
//! (no files) and the embedded faces when the build has them.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{CRAFT_FONTS, Face, FontBytes, FontDb, LocalFont, Pending, scan_dir, style_words, system_font_dirs};

fn entry(style: &str) -> Pending {
    Pending { path: format!("no-such-dir/{style}.ttf").into(), index: 0, style: style.into(), postscript: None, local: None, variable: false }
}

fn installed(families: &[(&str, &[&str])]) -> FontDb {
    let mut db = FontDb::default();
    for (family, styles) in families {
        db.pending.insert(family.to_lowercase(), ((*family).into(), styles.iter().map(|s| entry(s)).collect()));
    }
    db
}

fn resolved(db: &FontDb, family: &str, style: &str) -> (String, String) {
    db.resolve(family, style)
}

fn pair(family: &str, style: &str) -> (String, String) {
    (family.into(), style.into())
}

#[test]
fn a_legacy_family_name_finds_the_typographic_family() {
    // The fonts have typographic names: one family with every weight.
    let db = installed(&[("Synthetic Grotesk", &["Regular", "Medium", "SemiBold", "Bold", "SemiBold Italic"])]);
    assert_eq!(resolved(&db, "Synthetic Grotesk Medium", "Regular"), pair("synthetic grotesk", "Medium"));
    assert_eq!(resolved(&db, "Synthetic Grotesk SemiBold", "Italic"), pair("synthetic grotesk", "SemiBold Italic"));
    assert_eq!(resolved(&db, "Synthetic Grotesk Regular", "Regular"), pair("synthetic grotesk", "Regular"));
    assert!(db.has_family("Synthetic Grotesk Medium"));
    // The typographic name as is.
    assert_eq!(resolved(&db, "Synthetic Grotesk", "Semibold"), pair("synthetic grotesk", "Semibold"));
    // A width isn't a weight: a missing condensed family stays missing.
    assert!(!db.has_family("Synthetic Grotesk Condensed"));
    assert!(!db.has_family("Synthetic"), "a family isn't found by a part of its name");
}

#[test]
fn a_typographic_name_finds_a_family_installed_per_weight() {
    // The fonts have only legacy names: a family per weight beyond the four basic styles.
    let db = installed(&[
        ("Synthetic Serif", &["Regular", "Italic", "Bold", "Bold Italic"]),
        ("Synthetic Serif Medium", &["Regular", "Italic"]),
        ("Synthetic Serif SemiBold", &["Regular"]),
    ]);
    assert_eq!(resolved(&db, "Synthetic Serif", "Medium"), pair("synthetic serif medium", "Regular"));
    assert_eq!(resolved(&db, "Synthetic Serif", "Medium Italic"), pair("synthetic serif medium", "Italic"));
    assert_eq!(resolved(&db, "Synthetic Serif", "Semi Bold"), pair("synthetic serif semibold", "Regular"));
    assert_eq!(resolved(&db, "Synthetic Serif", "Bold"), pair("synthetic serif", "Bold"), "a style the family has stays in it");
    // A weight number keeps the family and goes by weight.
    assert_eq!(resolved(&db, "Synthetic Serif", "600"), pair("synthetic serif", "600"));
    assert_eq!(figcraft_doc::style_weight("600"), 600);
    assert_eq!(figcraft_doc::style_weight("600 Italic"), 600);
    // Only some weights installed: the family is there all the same.
    let db = installed(&[("Synthetic Serif Medium", &["Regular"])]);
    assert!(db.has_family("Synthetic Serif"));
    assert_eq!(resolved(&db, "Synthetic Serif", "Medium"), pair("synthetic serif medium", "Regular"));
}

#[test]
fn case_and_spacing_dont_matter() {
    let db = installed(&[("Synthetic Mono", &["Regular"])]);
    for name in ["synthetic mono", "SYNTHETIC MONO", " Synthetic Mono ", "SyntheticMono", "Synthetic-Mono", "Synthetic_Mono"] {
        assert!(db.has_family(name), "{name}");
        assert_eq!(db.key(name), "synthetic mono", "{name}");
    }
    assert!(!db.has_family("Synthetic Monospace"));
}

#[test]
fn style_words_are_weights_and_slopes() {
    for s in ["Medium", "Semi Bold", "SemiBold Italic", "600", "Extra Light", "Black Oblique"] {
        assert!(style_words(s), "{s}");
    }
    for s in ["", "Sans", "Condensed", "Display", "Text", "1200"] {
        assert!(!style_words(s), "{s}");
    }
}

#[test]
fn faces_are_found_and_listed_under_either_name() {
    // An embedded face stands in for an installed one, filed under synthetic legacy names.
    let Some(f) = CRAFT_FONTS.first() else { return };
    let face = |family: &str, style: &str| Face::from_bytes(FontBytes::Static(f.bytes), 0, Some(family), Some(style)).unwrap();
    let mut db = FontDb::default();
    db.add(face("Synthetic Display", "Regular"));
    let medium = db.add(face("Synthetic Display Medium", "Regular"));
    let found = db.find("Synthetic Display", "Medium").unwrap();
    assert!(Arc::ptr_eq(&found, &medium), "the legacy family's face");
    assert!(db.styles("Synthetic Display").contains(&"Medium".to_string()), "{:?}", db.styles("Synthetic Display"));
    // The other way round: a design names the legacy family, the typographic one is installed.
    let mut db = FontDb::default();
    db.add(face("Synthetic Text", "Regular"));
    let semibold = db.add(face("Synthetic Text", "SemiBold"));
    assert!(Arc::ptr_eq(&db.find("Synthetic Text SemiBold", "Regular").unwrap(), &semibold));
    assert!(Arc::ptr_eq(&db.find("synthetictext", "Semibold").unwrap(), &semibold));
}

#[test]
fn a_family_per_weight_offers_its_italics_too() {
    // Listed by name before anything is read: Synthetic Slab Bold's Italic face is Bold Italic.
    let local = |id: usize, family: &str, style: &str| LocalFont { id, family: family.into(), style: style.into(), postscript: String::new() };
    let mut db = FontDb::default();
    db.add_local(vec![
        local(0, "Synthetic Slab", "Regular"),
        local(1, "Synthetic Slab", "Italic"),
        local(2, "Synthetic Slab Bold", "Regular"),
        local(3, "Synthetic Slab Bold", "Italic"),
    ]);
    let listed = |db: &mut FontDb| db.style_weights("Synthetic Slab");
    let want = |v: &[(&str, u16)]| v.iter().map(|(s, w)| ((*s).to_string(), *w)).collect::<Vec<_>>();
    assert_eq!(listed(&mut db), want(&[("Regular", 400), ("Italic", 400), ("Bold", 700), ("Bold Italic", 700)]));
    assert_eq!(resolved(&db, "Synthetic Slab", "Bold Italic"), pair("synthetic slab bold", "Italic"), "the style drawn by that face");
    // Faces read give their own weights: Synthetic Slab Semi Light's are 350, not the name's 300.
    let stand_in = CRAFT_FONTS.first().map(|f| f.bytes.to_vec()).or_else(|| {
        let mut installed = BTreeMap::new();
        for dir in system_font_dirs() {
            scan_dir(&dir, 0, &mut installed);
        }
        installed.values().flat_map(|(_, v)| v).find_map(|p| std::fs::read(&p.path).ok())
    });
    let Some(bytes) = stand_in.map(Arc::new) else {
        eprintln!("skipping the read faces: no font to stand in");
        return;
    };
    let face = |family: &str, style: &str, weight: u16, italic: bool| {
        let mut f = Face::from_bytes(FontBytes::Shared(bytes.clone()), 0, Some(family), Some(style)).unwrap();
        f.instances.clear();
        (f.weight, f.italic) = (weight, italic);
        f
    };
    let mut db = FontDb::default();
    db.add(face("Synthetic Slab", "Regular", 400, false));
    db.add(face("Synthetic Slab Semi Light", "Regular", 350, false));
    db.add(face("Synthetic Slab Semi Light", "Italic", 350, true));
    assert_eq!(listed(&mut db), want(&[("Semi Light", 350), ("Semi Light Italic", 350), ("Regular", 400)]));
}

#[test]
fn a_well_known_family_that_isnt_installed_draws_with_a_close_stand_in_in_its_style() {
    // #1237: the default face (the first of Inter, Helvetica…, in Regular) stood in for every
    // missing family, so code set in Menlo came out proportional and SF Pro Bold came out regular.
    let Some(f) = CRAFT_FONTS.first() else { return };
    let face = |family: &str, style: &str| Face::from_bytes(FontBytes::Static(f.bytes), 0, Some(family), Some(style)).unwrap();
    let mut db = FontDb::default();
    let inter = db.add(face("Inter", "Regular"));
    let inter_bold = db.add(face("Inter", "Bold"));
    let roboto = db.add(face("Roboto", "Regular"));
    let consolas = db.add(face("Consolas", "Regular"));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Menlo", "Regular").unwrap(), &consolas), "a code font for a code font");
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Google Sans", "Regular").unwrap(), &roboto), "ahead of the default");
    assert!(Arc::ptr_eq(&db.find_or_stand_in("SF Pro Display", "Bold").unwrap(), &inter_bold), "the style asked for");
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Unknown", "Regular").unwrap(), &inter), "others: the default family");
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Unknown", "Bold").unwrap(), &inter_bold), "in the style asked for (#3447)");
    // The stand-in only draws: the family itself is still missing.
    assert!(!db.has_family("Menlo") && !db.has_family("Google Sans"));
}

#[test]
fn a_missing_family_names_the_family_that_stands_in_for_it() {
    // Synthetic faces under the stand-ins' names: only the names matter here.
    let bytes: &'static [u8] = Box::leak(super::fallback_tests::synthetic_font_with_advance("Synthetic Stand-in", 500).into_boxed_slice());
    let face = |family: &str, style: &str| Face::from_bytes(FontBytes::Static(bytes), 0, Some(family), Some(style)).unwrap();
    let mut db = FontDb::default();
    assert_eq!(db.stand_in_family("SF Pro", "Regular"), None, "no font at all");
    db.add(face("Pretendard", "Regular"));
    assert_eq!(db.stand_in_family("SF Pro", "Regular").as_deref(), Some("Pretendard"));
    db.add(face("Inter", "Regular"));
    db.add(face("Consolas", "Regular"));
    // #3447: a missing family not in the stand-in table draws in the default family's face nearest
    // its style, not always its Regular.
    let inter_bold = db.add(face("Inter", "Bold"));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Unknown", "Bold").unwrap(), &inter_bold));
    assert_eq!(db.stand_in_family("SF Pro", "Regular").as_deref(), Some("Inter"), "the first one installed");
    assert_eq!(db.stand_in_family("SF Pro Display", "Bold").as_deref(), Some("Inter"));
    assert_eq!(db.stand_in_family("Menlo", "Regular").as_deref(), Some("Consolas"));
    assert_eq!(db.stand_in_family("Synthetic Unknown", "Regular").as_deref(), Some("Inter"), "others: the default face");
    // A weight installed as a family of its own stands in for that weight only: Google Sans
    // Medium draws in Roboto Medium, its other styles in Inter, as the text draws them.
    let medium = db.add(face("Roboto Medium", "Regular"));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Google Sans", "Medium").unwrap(), &medium));
    assert_eq!(db.stand_in_family("Google Sans", "Medium").as_deref(), Some("Roboto Medium"));
    assert_eq!(db.stand_in_family("Google Sans", "Regular").as_deref(), Some("Inter"));
    // A text whose style is empty draws in the face nearest Regular, not in the Medium family.
    assert_eq!(db.stand_in_family("Google Sans", "").as_deref(), Some("Inter"));
}

#[test]
fn a_missing_familys_fallback_says_whether_it_keeps_the_style_asked_for() {
    // #3447: the warning for a missing family names a style its fallback face can't draw.
    let bytes: &'static [u8] = Box::leak(super::fallback_tests::synthetic_font_with_advance("Synthetic Stand-in", 500).into_boxed_slice());
    let face = |family: &str, style: &str, weight: u16, italic: bool| {
        let mut f = Face::from_bytes(FontBytes::Static(bytes), 0, Some(family), Some(style)).unwrap();
        f.instances.clear();
        (f.weight, f.italic) = (weight, italic);
        f
    };
    let mut db = FontDb::default();
    // The default family in Regular only: Bold draws in Regular, which doesn't keep it.
    db.add(face("Arial", "Regular", 400, false));
    let drawn = db.find_or_stand_in("Synthetic Unknown", "Bold").unwrap();
    assert!(drawn.draws_style("Regular") && !drawn.draws_style("Bold") && !drawn.draws_style("Italic"));
    db.add(face("Arial", "Bold", 700, false));
    assert!(db.find_or_stand_in("Synthetic Unknown", "Bold").unwrap().draws_style("Bold"));
    // An upright variable face slants through its `ital` or `slnt` axis and spans its weights.
    let axis = |tag: &str, min: f64, max: f64| super::Axis { tag: tag.into(), name: tag.into(), min, default: min.max(0.0), max, hidden: false };
    let mut variable = face("Synthetic Variable", "Regular", 400, false);
    variable.axes = vec![axis("wght", 100.0, 900.0)];
    assert!(variable.draws_style("Black") && !variable.draws_style("Bold Italic"));
    variable.axes.push(axis("ital", 0.0, 1.0));
    assert!(variable.draws_style("Bold Italic"));
    variable.axes[1] = axis("slnt", -10.0, 0.0);
    assert!(variable.draws_style("Thin Italic"));
    // None of the default families: the first family read, in its face nearest the style.
    let mut db = FontDb::default();
    db.add(face("Synthetic Other", "Regular", 400, false));
    let bold = db.add(face("Synthetic Other", "Bold", 700, false));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Unknown", "Bold").unwrap(), &bold));
}

#[test]
fn a_missing_cjk_family_draws_with_an_installed_one_of_its_language() {
    // #1223: Noto Sans SC missing drew Latin in the default face and each ideograph from the first
    // fallback with it, a Japanese design before a Chinese one.
    let Some(f) = CRAFT_FONTS.first() else { return };
    let face = |family: &str| Face::from_bytes(FontBytes::Static(f.bytes), 0, Some(family), Some("Regular")).unwrap();
    let mut db = FontDb::default();
    let inter = db.add(face("Inter"));
    let hiragino = db.add(face("Hiragino Sans"));
    let pingfang_sc = db.add(face("PingFang SC"));
    let pingfang_tc = db.add(face("PingFang TC"));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Noto Sans SC", "Regular").unwrap(), &pingfang_sc));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Source Han Sans TW", "Regular").unwrap(), &pingfang_tc));
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Noto Sans JP", "Regular").unwrap(), &hiragino));
    // No installed family of its language: the default, as before.
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Noto Sans KR", "Regular").unwrap(), &inter));
    assert!(!db.has_family("Noto Sans SC"));
}

#[test]
fn a_users_stand_in_wins_over_the_built_in_one_and_the_default() {
    // Synthetic faces under the families' names: only the names matter here.
    let bytes: &'static [u8] = Box::leak(super::fallback_tests::synthetic_font_with_advance("Synthetic Stand-in", 500).into_boxed_slice());
    let face = |family: &str, style: &str| Face::from_bytes(FontBytes::Static(bytes), 0, Some(family), Some(style)).unwrap();
    let mut db = FontDb::default();
    let inter = db.add(face("Inter", "Regular"));
    let inter_bold = db.add(face("Inter", "Bold"));
    let pretendard = db.add(face("Pretendard", "Regular"));
    let mono = db.add(face("Synthetic Mono", "Regular"));
    let names = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    // Over the built-in table: SF Pro draws in Pretendard instead of Inter.
    let set = db.set_stand_in(" SF Pro ", &names(&["Not Installed", "Pretendard", "pretendard"])).unwrap();
    assert_eq!(set, super::StandIn { family: "SF Pro".into(), uses: names(&["Not Installed", "Pretendard"]), from_env: false });
    assert!(Arc::ptr_eq(&db.find_or_stand_in("SF Pro", "Regular").unwrap(), &pretendard), "the first one installed");
    assert!(Arc::ptr_eq(&db.find_or_stand_in("sf-pro", "Regular").unwrap(), &pretendard), "any spelling");
    assert_eq!(db.stand_in_family("SF Pro", "Regular").as_deref(), Some("Pretendard"));
    // Over the default face: a family the table doesn't know.
    db.set_stand_in("Synthetic Code", &names(&["Synthetic Mono"])).unwrap();
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Code", "Regular").unwrap(), &mono));
    // It only draws: the family stays missing.
    assert!(!db.has_family("SF Pro") && !db.has_family("Synthetic Code"));
    // None of its families installed: the built-in stand-in, then the default, in the style asked.
    db.set_stand_in("SF Pro", &names(&["Not Installed"])).unwrap();
    assert!(Arc::ptr_eq(&db.find_or_stand_in("SF Pro", "Bold").unwrap(), &inter_bold), "the built-in table");
    db.set_stand_in("Synthetic Code", &names(&["Also Not Installed"])).unwrap();
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Synthetic Code", "Regular").unwrap(), &inter), "the default face");
    // An installed family draws in its own faces whatever is set for it.
    db.set_stand_in("Inter", &names(&["Pretendard"])).unwrap();
    assert!(Arc::ptr_eq(&db.find_or_stand_in("Inter", "Regular").unwrap(), &inter));
    // Cleared: the built-in table again.
    assert_eq!(db.clear_stand_in("sf pro").map(|s| s.family), Some("SF Pro".into()));
    assert_eq!(db.clear_stand_in("SF Pro"), None);
    assert!(Arc::ptr_eq(&db.find_or_stand_in("SF Pro", "Regular").unwrap(), &inter));
    assert_eq!(db.user_stand_ins().len(), 2);
    assert_eq!(db.clear_stand_ins().len(), 2);
    assert!(db.user_stand_ins().is_empty());
}

#[test]
fn invalid_stand_ins_are_refused_with_a_reason() {
    let names = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let mut db = FontDb::default();
    for (family, uses) in [
        ("", names(&["Inter"])),
        ("  ", names(&["Inter"])),
        ("SF Pro", names(&[])),
        ("SF Pro", names(&["Inter", " "])),
        ("SF Pro", names(&["SF-Pro"])),
        ("SF\u{0}Pro", names(&["Inter"])),
        (&*"x".repeat(300), names(&["Inter"])),
        ("SF Pro", (0..20).map(|i| format!("Family {i}")).collect()),
    ] {
        let why = db.set_stand_in(family, &uses).unwrap_err();
        assert!(!why.is_empty());
    }
    assert!(db.user_stand_ins().is_empty(), "nothing refused is kept");
    for i in 0..super::MAX_STAND_INS {
        db.set_stand_in(&format!("Missing {i}"), &names(&["Inter"])).unwrap();
    }
    assert!(db.set_stand_in("One Too Many", &names(&["Inter"])).is_err());
    assert!(db.set_stand_in("Missing 0", &names(&["Roboto"])).is_ok(), "replacing one is fine");
}

#[test]
fn the_environment_variable_sets_stand_ins_and_notes_what_it_ignores() {
    let mut db = FontDb::default();
    db.load_stand_ins(" SF Pro = Pretendard , Inter ; Menlo=JetBrains Mono;;junk; =Inter; Euclid= ;Google Sans=Google Sans;SF Mono=Consolas,,Menlo");
    let set = db.user_stand_ins();
    let got: Vec<(&str, Vec<&str>, bool)> =
        set.iter().map(|s| (s.family.as_str(), s.uses.iter().map(String::as_str).collect(), s.from_env)).collect();
    assert_eq!(got, vec![("Menlo", vec!["JetBrains Mono"], true), ("SF Pro", vec!["Pretendard", "Inter"], true)]);
    // `junk`, the empty family, Euclid with nothing to draw it with, Google Sans for itself, and
    // SF Mono with an empty name among its families, as `set_stand_in` refuses it.
    assert_eq!(db.stand_in_notes().len(), 5, "{:?}", db.stand_in_notes());
    assert!(db.stand_in_notes().iter().any(|n| n.contains("empty")), "{:?}", db.stand_in_notes());
    assert!(db.stand_in_notes().iter().all(|n| n.starts_with(super::STAND_INS_ENV)));
    // Nothing at all, or only separators: nothing set, nothing to note.
    let mut db = FontDb::default();
    db.load_stand_ins(" ; ;");
    assert!(db.user_stand_ins().is_empty() && db.stand_in_notes().is_empty());
}

#[test]
fn a_stand_in_is_put_back_as_it_was() {
    let names = |v: &[&str]| v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    let mut db = FontDb::default();
    db.set_stand_in("SF Pro", &names(&["Inter"])).unwrap();
    let was = db.user_stand_in("sf-pro");
    assert_eq!(was.as_ref().map(|s| s.uses.clone()), Some(names(&["Inter"])), "any spelling");
    db.set_stand_in("SF Pro", &names(&["Roboto"])).unwrap();
    db.restore_stand_in("SF Pro", was.clone());
    assert_eq!(db.user_stand_in("SF Pro"), was);
    assert_eq!(db.user_stand_in("Menlo"), None);
    db.set_stand_in("Menlo", &names(&["Consolas"])).unwrap();
    db.restore_stand_in("menlo", None);
    assert_eq!(db.user_stand_in("Menlo"), None, "none set before: none again");
    assert_eq!(db.user_stand_ins().len(), 1, "the others are left alone");
}

#[test]
fn an_environment_stand_in_naming_no_installed_family_is_noted_and_kept() {
    let bytes: &'static [u8] = Box::leak(super::fallback_tests::synthetic_font_with_advance("Synthetic Stand-in", 500).into_boxed_slice());
    let mut db = FontDb::default();
    db.add(Face::from_bytes(FontBytes::Static(bytes), 0, Some("Inter"), Some("Regular")).unwrap());
    db.load_stand_ins("SF Pro=Not Installed;Menlo=Inter");
    assert!(db.stand_in_notes().is_empty(), "both are well formed");
    let notes = db.unavailable_stand_in_notes();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("SF Pro") && notes[0].contains("Not Installed"));
    assert_eq!(db.user_stand_ins().len(), 2, "kept, for a family installed later");
}
