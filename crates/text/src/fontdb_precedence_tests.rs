//! #2888: bundled faces keep a document's metrics portable across installed font versions.
//! Explicit `text.loadFont` remains the way to choose another version (#2092).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::fallback_tests::synthetic_font_with_advance;
use super::{Face, FontBytes, FontDb, NamedInstance, Pending};

fn stand_in() -> &'static [u8] {
    Box::leak(synthetic_font_with_advance("Brand Sans", 400).into_boxed_slice())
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
fn a_built_in_face_wins_over_an_installed_one_and_a_loaded_one_over_both() {
    let bytes = stand_in();
    let mut db = FontDb::default();
    db.add(face(bytes, true, "Regular", "Built-in-Regular"));
    db.add(face(bytes, true, "Bold", "Built-in-Bold"));
    db.add(face(bytes, false, "Regular", "Installed-Regular"));
    assert_eq!(drawn(&db, "Regular").as_deref(), Some("Built-in-Regular"));
    // A style only built in stays built in; the installed Regular doesn't stand in for it.
    assert_eq!(drawn(&db, "Bold").as_deref(), Some("Built-in-Bold"));
    // A colliding named instance also leaves the built-in style authoritative.
    let mut variable = face(bytes, false, "Light", "Installed-Variable");
    variable.instances.push(NamedInstance { name: "Bold".into(), coords: Vec::new(), postscript: None });
    variable.instances.push(NamedInstance { name: "Extra Bold".into(), coords: Vec::new(), postscript: None });
    db.add(variable);
    assert_eq!(drawn(&db, "Bold").as_deref(), Some("Built-in-Bold"));
    assert_eq!(drawn(&db, "Extra Bold").as_deref(), Some("Installed-Variable"), "an installed-only named instance is still available");
    db.add(face(bytes, false, "Semi Bold", "Installed-SemiBold"));
    assert_eq!(drawn(&db, "Semi Bold").as_deref(), Some("Installed-SemiBold"), "an installed-only style is still available");
    db.add_loaded(face(bytes, false, "Regular", "Loaded-Regular"));
    assert_eq!(drawn(&db, "Regular").as_deref(), Some("Loaded-Regular"));
    db.add_loaded(face(bytes, false, "Regular", "Loaded-Latest"));
    assert_eq!(drawn(&db, "Regular").as_deref(), Some("Loaded-Latest"));
}

#[test]
fn an_installed_style_is_discovered_without_overriding_the_built_in_face() {
    let bytes = stand_in();
    let dir = std::env::temp_dir().join(format!("figcraft-precedence-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("BrandSans-Regular.ttf");
    std::fs::write(&path, bytes).expect("font file");
    let mut db = FontDb::default();
    db.add(face(bytes, true, "Regular", "Built-in-Regular"));
    let installed = |style: &str| Pending { path: path.clone(), index: 0, style: style.into(), postscript: None, local: None };
    db.merge_scan(BTreeMap::from([("brand sans".into(), ("Brand Sans".into(), vec![installed("Regular"), installed("Semi Bold")]))]));
    assert!(db.styles("Brand Sans").iter().any(|s| s == "Semi Bold"));
    let f = db.find("Brand Sans", "Regular").expect("a face");
    assert!(matches!(f.bytes, FontBytes::Static(_)), "the built-in metrics remain portable");
    assert!(db.find("Brand Sans", "Semi Bold").is_some_and(|f| !matches!(f.bytes, FontBytes::Static(_))), "installed-only styles still draw");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn installing_another_version_does_not_reflow_fixed_width_text() {
    use figcraft_doc::{TextAutoResize, TextData};

    // Original synthetic faces, not copies of Inter: only horizontal advances differ. At 26 px,
    // five letters measure about 52 px bundled and 78 px installed, straddling both reported boxes.
    // A unique family leaves other tests' process-wide fonts intact.
    let family = "Portable Layout 2888";
    let bundled = Box::leak(synthetic_font_with_advance(family, 400).into_boxed_slice());
    let installed = synthetic_font_with_advance(family, 600);
    let bundled_face = Face::from_bytes(FontBytes::Static(bundled), 0, Some(family), Some("Semi Bold")).expect("synthetic face");
    super::db().write().unwrap().add(bundled_face);
    let layout = |word: &str, width: f64| {
        let mut text = TextData::new(word);
        text.style.font_family = family.into();
        text.style.font_style = "Semi Bold".into();
        text.style.font_size = 26.0;
        text.auto_resize = TextAutoResize::None;
        crate::layout(&text, Some(width), Some(36.0))
    };
    let before: Vec<_> = [("Photo", 74.0), ("Craft", 63.0)].into_iter().map(|(s, w)| layout(s, w)).collect();
    for l in &before {
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].char_end, 5);
        assert!(l.lines[0].width > 0.0 && l.lines[0].width < 63.0);
        assert_eq!(l.glyphs.len(), 5);
        assert!(l.glyphs.iter().all(|g| g.face.family == family));
    }
    let face = || Face::from_bytes(FontBytes::Shared(Arc::new(installed.clone())), 0, Some(family), Some("Semi Bold")).expect("synthetic face");
    super::db().write().unwrap().add(face());
    for ((word, width), old) in [("Photo", 74.0), ("Craft", 63.0)].into_iter().zip(before) {
        let after = layout(word, width);
        assert_eq!(after.lines.len(), 1, "installed metrics must not wrap {word}");
        assert_eq!(after.lines[0].char_end, 5);
        assert_eq!(after.lines[0].width, old.lines[0].width);
        assert_eq!(after.glyphs[0].face.id, old.glyphs[0].face.id);
    }
    // Explicitly loading that same version still chooses its metrics and demonstrates that the
    // fixture really exercises wrapping rather than ignoring the second face.
    super::db().write().unwrap().add_loaded(face());
    for (word, width) in [("Photo", 74.0), ("Craft", 63.0)] {
        let loaded = layout(word, width);
        assert_eq!(loaded.lines.len(), 2, "explicitly chosen wide metrics wrap {word}");
        assert!(loaded.lines[0].char_end < 5);
    }
}

/// A file records the face a style draws in (#1025) only when the database has that very style:
/// a near style drawn in its place is no record of the font the file names.
#[test]
fn a_style_has_an_identity_only_when_its_own_face_or_named_instance_is_here() {
    let Some(bytes) = stand_in() else {
        eprintln!("skipping: no font to stand in");
        return;
    };
    let mut db = FontDb::default();
    db.add(face(bytes, false, "Regular", "Brand-Regular"));
    let regular = db.identity("Brand Sans", "Regular").map(|i| i.postscript);
    assert_eq!(regular, Some(Some("Brand-Regular".into())));
    assert!(db.find("Brand Sans", "Black").is_some(), "a near style draws");
    assert_eq!(db.identity("Brand Sans", "Black"), None, "but isn't the face the file names");
    let mut variable = face(bytes, false, "Light", "Brand-Variable");
    variable.instances.push(NamedInstance { name: "Black".into(), coords: Vec::new(), postscript: Some("Brand-Black".into()) });
    db.add(variable);
    assert_eq!(db.identity("Brand Sans", "Black").and_then(|i| i.postscript).as_deref(), Some("Brand-Black"));
    assert_eq!(db.identity("No Such Family", "Regular"), None);
}
