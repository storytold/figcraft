//! #2092: of the faces of one family and style, a loaded one draws first (the latest load first),
//! then an installed one, then the built-in one, so a document drawn with an older version of a
//! built-in family (Inter 3.19 where FigCraft embeds 4.x) measures with that version.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{CRAFT_FONTS, Face, FontBytes, FontDb, NamedInstance, Pending, scan_dir, system_font_dirs};

/// Any embedded or installed font's bytes, to stand in for every face (`None`: no font at all).
fn stand_in() -> Option<&'static [u8]> {
    CRAFT_FONTS.first().map(|f| f.bytes).or_else(|| {
        let mut installed = BTreeMap::new();
        for dir in system_font_dirs() {
            scan_dir(&dir, 0, &mut installed);
        }
        let bytes = installed.values().flat_map(|(_, v)| v).find_map(|p| std::fs::read(&p.path).ok())?;
        Some(&*Box::leak(bytes.into_boxed_slice()))
    })
}

/// A face of "Brand Sans" in `style`, named `name`: built-in (static bytes) or installed.
fn face(bytes: &'static [u8], built_in: bool, style: &str, name: &str) -> Face {
    let data = if built_in { FontBytes::Static(bytes) } else { FontBytes::Shared(Arc::new(bytes.to_vec())) };
    let Some(mut f) = Face::from_bytes(data, 0, Some("Brand Sans"), Some(style)) else { panic!("the stand-in is a font") };
    // A variable stand-in's named instances aren't this family's styles.
    f.instances.clear();
    f.postscript = Some(name.into());
    f
}

fn drawn(db: &FontDb, style: &str) -> Option<String> {
    db.best("Brand Sans", style).and_then(|f| f.postscript.clone())
}

#[test]
fn an_installed_face_wins_over_the_built_in_one_and_a_loaded_one_over_both() {
    let Some(bytes) = stand_in() else {
        eprintln!("skipping: no font to stand in");
        return;
    };
    let mut db = FontDb::default();
    db.add(face(bytes, true, "Regular", "Built-in-Regular"));
    db.add(face(bytes, true, "Bold", "Built-in-Bold"));
    db.add(face(bytes, false, "Regular", "Installed-Regular"));
    assert_eq!(drawn(&db, "Regular").as_deref(), Some("Installed-Regular"));
    // A style only built in stays built in; the installed Regular doesn't stand in for it.
    assert_eq!(drawn(&db, "Bold").as_deref(), Some("Built-in-Bold"));
    // An installed variable font names the style through a named instance: it wins too.
    let mut variable = face(bytes, false, "Light", "Installed-Variable");
    variable.instances.push(NamedInstance { name: "Bold".into(), coords: Vec::new() });
    db.add(variable);
    assert_eq!(drawn(&db, "Bold").as_deref(), Some("Installed-Variable"));
    db.add_loaded(face(bytes, false, "Regular", "Loaded-Regular"));
    assert_eq!(drawn(&db, "Regular").as_deref(), Some("Loaded-Regular"));
}

#[test]
fn an_installed_style_the_built_in_family_has_is_read_and_drawn() {
    let Some(bytes) = stand_in() else {
        eprintln!("skipping: no font to stand in");
        return;
    };
    let dir = std::env::temp_dir().join(format!("figcraft-precedence-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("BrandSans-Regular.ttf");
    std::fs::write(&path, bytes).expect("font file");
    let mut db = FontDb::default();
    db.add(face(bytes, true, "Regular", "Built-in-Regular"));
    let installed = Pending { path: path.clone(), index: 0, style: "Regular".into(), postscript: None, local: None };
    db.merge_scan(BTreeMap::from([("brand sans".into(), ("Brand Sans".into(), vec![installed]))]));
    let f = db.find("Brand Sans", "Regular").expect("a face");
    assert!(!matches!(f.bytes, FontBytes::Static(_)), "the installed file draws, not the built-in face");
    let _ = std::fs::remove_dir_all(&dir);
}
