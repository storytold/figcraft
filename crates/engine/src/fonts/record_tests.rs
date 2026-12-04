//! What a saved file records of its fonts (#1025) and how `text.usedFonts` compares that with the
//! fonts here.

use serde_json::{Value, json};

use super::*;
use crate::params::id_of;
use figcraft_doc::FontRecord;

/// A text layer set in `family` `style`.
fn text(s: &mut Session, family: &str, style: &str) {
    let id = id_of(&s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(id).unwrap().kind {
        t.style.font_family = family.into();
        t.style.font_style = style.into();
    }
}

/// A family and style this machine has (built in or installed), if it has any font at all.
fn here() -> Option<(String, String)> {
    figcraft_text::scan_system_fonts();
    figcraft_text::family_names().into_iter().find_map(|family| {
        figcraft_text::family_styles(&family)
            .into_iter()
            .find(|style| figcraft_text::face_identity(&family, style).is_some())
            .map(|style| (family, style))
    })
}

/// The fonts of the file `s`'s document saves to, read back.
fn saved_fonts(s: &Session) -> Vec<FontRecord> {
    let bytes = crate::cmd::file::file_bytes(s.ds().unwrap()).unwrap();
    figcraft_format::load_bytes(&bytes).unwrap().0.fonts
}

fn used_fonts(s: &mut Session) -> Vec<Value> {
    s.execute("text.usedFonts", &json!({})).unwrap()["fonts"].as_array().unwrap().clone()
}

#[test]
fn saving_records_the_face_here_and_keeps_what_the_file_knew_of_one_that_isnt() {
    let mut s = Session::new();
    let elsewhere = FontRecord {
        version: Some("Version 2.5".into()),
        postscript: Some("RecordedSans-Heavy".into()),
        source: Some("Font Shop".into()),
        ..FontRecord::named("FigCraft Recorded Sans", "Heavy")
    };
    s.doc_mut().unwrap().fonts = vec![elsewhere.clone(), FontRecord::named("FigCraft Unused Sans", "Regular")];
    text(&mut s, "FigCraft Recorded Sans", "Heavy");
    let fonts = saved_fonts(&s);
    assert!(fonts.contains(&elsewhere), "a font this computer lacks keeps its record: {fonts:?}");
    assert!(!fonts.iter().any(|r| r.family == "FigCraft Unused Sans"), "a font no text uses is dropped: {fonts:?}");

    let Some((family, style)) = here() else {
        eprintln!("skipping the rest: no font on this machine");
        return;
    };
    text(&mut s, &family, &style);
    let identity = figcraft_text::face_identity(&family, &style).unwrap();
    let fonts = saved_fonts(&s);
    let recorded = fonts.iter().find(|r| r.is(&family, &style)).unwrap_or_else(|| panic!("{family} {style} recorded: {fonts:?}"));
    assert_eq!((&recorded.postscript, &recorded.version), (&identity.postscript, &identity.version));
}

#[test]
fn used_fonts_tells_another_version_from_the_same_face_and_a_missing_one() {
    let mut s = Session::new();
    text(&mut s, "FigCraft Absent Sans", "Bold");
    let Some((family, style)) = here() else {
        eprintln!("skipping: no font on this machine");
        return;
    };
    text(&mut s, &family, &style);
    let identity = figcraft_text::face_identity(&family, &style).unwrap();
    let matching = |s: &mut Session| -> Vec<(String, String)> {
        used_fonts(s).iter().map(|f| (f["family"].as_str().unwrap().to_string(), f["match"].as_str().unwrap().to_string())).collect()
    };
    let unrecorded = matching(&mut s);
    assert!(unrecorded.contains(&("FigCraft Absent Sans".into(), "missing".into())), "{unrecorded:?}");
    assert!(unrecorded.contains(&(family.clone(), "installed".into())), "nothing recorded to compare: {unrecorded:?}");

    s.doc_mut().unwrap().fonts =
        vec![FontRecord { postscript: identity.postscript.clone(), version: identity.version.clone(), ..FontRecord::named(&family, &style) }];
    assert!(matching(&mut s).contains(&(family.clone(), "exact".into())));
    s.doc_mut().unwrap().fonts = vec![FontRecord { version: Some("FigCraft test version".into()), ..FontRecord::named(&family, &style) }];
    let other = matching(&mut s);
    if identity.version.is_some() {
        assert!(other.contains(&(family.clone(), "otherVersion".into())), "{other:?}");
    }
}

#[test]
fn fonts_bound_through_variables_are_recorded_in_every_mode() {
    let mut s = Session::new();
    text(&mut s, "FigCraft Bound Light", "Heavy");
    s.execute("variable.createCollection", &json!({"name": "Type", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Type", "name": "Family", "type": "string", "value": "FigCraft Bound Light"})).unwrap();
    s.execute("variable.set", &json!({"variable": "Family", "mode": "Dark", "value": "FigCraft Bound Dark"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Type", "name": "Style", "type": "string", "value": "Heavy"})).unwrap();
    s.execute("variable.set", &json!({"variable": "Style", "mode": "Dark", "value": "Thin"})).unwrap();
    let layer = s.doc().unwrap().nodes().find(|n| matches!(n.kind, NodeKind::Text(_))).unwrap().id;
    for (key, name) in [("fontFamily", "Family"), ("fontStyle", "Style")] {
        let var = s.doc().unwrap().variables.get(name).unwrap().id.clone();
        s.doc_mut().unwrap().get_mut(layer).unwrap().bound.insert(key.into(), var);
    }
    let dark = FontRecord { version: Some("Version 3".into()), ..FontRecord::named("FigCraft Bound Dark", "Thin") };
    s.doc_mut().unwrap().fonts = vec![dark.clone()];

    let listed: Vec<(String, String)> =
        used_fonts(&mut s).iter().map(|f| (f["family"].as_str().unwrap().to_string(), f["style"].as_str().unwrap().to_string())).collect();
    assert!(listed.contains(&("FigCraft Bound Dark".into(), "Thin".into())), "the other mode's family and style: {listed:?}");
    assert!(!listed.contains(&("FigCraft Bound Dark".into(), "Heavy".into())), "no mode pairs them: {listed:?}");
    assert!(saved_fonts(&s).contains(&dark), "its record survives a save");
}

#[test]
fn a_recorded_field_the_face_here_lacks_is_no_exact_match() {
    let recorded = FontRecord { postscript: Some("Brand-Bold".into()), version: Some("Version 2".into()), ..FontRecord::named("Brand", "Bold") };
    let used = |postscript: Option<&str>, version: Option<&str>| UsedFont {
        recorded: recorded.clone(),
        here: Some(figcraft_text::FaceIdentity { postscript: postscript.map(Into::into), version: version.map(Into::into) }),
    };
    assert_eq!(used(Some("Brand-Bold"), Some("Version 2")).matches(), FontMatch::Exact);
    assert_eq!(used(Some("Brand-Bold"), None).matches(), FontMatch::OtherVersion);
    assert_eq!(used(None, Some("Version 2")).matches(), FontMatch::OtherVersion);
}
