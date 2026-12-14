use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::import_report::Report;
use crate::layers_drag_tests::Ui;

/// A saved file with text in `families` (the first two layers share the first family).
fn saved(name: &str, families: &[&str]) -> String {
    let mut s = Session::new();
    for (i, f) in families.iter().chain(families.first()).enumerate() {
        s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 40 * i, "props": {"fontFamily": f}})).unwrap();
    }
    let path = std::env::temp_dir().join(format!("figcraft-missing-fonts-{name}-{}.figcraft", std::process::id()));
    let path = path.to_string_lossy().into_owned();
    s.execute("file.saveAs", &json!({"path": path})).unwrap();
    path
}

/// The installed fonts are indexed, as the desktop app does at startup.
fn fonts_indexed() -> bool {
    figcraft_text::scan_system_fonts();
    figcraft_text::installed_fonts_known()
}

/// The families a missing family's text in Regular draws in here (the default face's for
/// made-up names).
fn stand_in(family: &str) -> Value {
    json!(figcraft_text::stand_in_family(family, "Regular").into_iter().collect::<Vec<_>>())
}

fn listed(u: &Ui) -> Value {
    u.app.inspect()["missingFonts"].clone()
}

#[test]
fn opening_a_file_lists_its_missing_fonts_and_not_the_installed_ones() {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return;
    }
    let installed = figcraft_text::family_names().into_iter().next();
    let mut families = vec!["FigCraft Missing UI"];
    families.extend(installed.as_deref());
    let path = saved("open", &families);
    let mut u = Ui::new(Session::new());
    // Programmatic opens (control channel, MCP, scripts) never open the window.
    u.app.run("file.open", json!({"path": path}));
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null);
    u.app.run("file.close", json!({}));

    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    u.frame(vec![]);
    let family = json!({"family": "FigCraft Missing UI", "layers": 2, "source": null, "shownIn": stand_in("FigCraft Missing UI")});
    assert_eq!(listed(&u), json!({"families": [family], "indexing": false, "consent": null}));
    u.frame(vec![]);
    let shown = u.frame_output(vec![]).shapes;
    assert!(crate::import_report_tests::shown_texts(shown).iter().any(|t| t == "2 text layers"));

    // It goes with its file.
    u.app.run("file.close", json!({}));
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null);
}

#[test]
fn a_queued_missing_font_is_only_offered_on_the_tab_that_uses_it() {
    assert!(fonts_indexed());
    let path = saved("inactive-tab", &["FigCraft Missing Background"]);
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    let owner = u.app.session.active;
    u.app.run_user("file.new", json!({"name": "Another document"}));
    let other = u.app.session.active;
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null);

    u.app.session.active = owner;
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["layers"], 2);
    u.app.session.active = other;
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null);
    u.app.session.active = owner;
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["family"], "FigCraft Missing Background");
}

#[test]
fn a_missing_family_names_the_family_its_text_is_shown_in() {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return;
    }
    if figcraft_text::has_family("SF Pro") {
        eprintln!("skipped: SF Pro is installed");
        return;
    }
    let Some(shown_in) = figcraft_text::stand_in_family("SF Pro", "Regular") else {
        eprintln!("skipped: no fonts on this machine");
        return;
    };
    if figcraft_text::has_family("Inter") {
        assert_eq!(shown_in, "Inter", "SF Pro draws in Inter when it is there");
    }
    let path = saved("stand-in", &["SF Pro"]);
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["shownIn"], json!([shown_in]));
    u.frame(vec![]);
    let shown = crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes);
    assert!(shown.iter().any(|t| *t == format!("Shown in {shown_in}")), "{shown:?}");
}

#[test]
fn a_file_without_missing_fonts_opens_no_window() {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return;
    }
    let Some(installed) = figcraft_text::family_names().into_iter().next() else {
        eprintln!("skipped: no fonts on this machine");
        return;
    };
    let path = saved("clean", &[&installed]);
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null);
    assert!(u.app.ui.font_checks.is_empty(), "the check ran");
}

#[test]
fn it_waits_for_the_import_report_to_close() {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return;
    }
    let path = saved("report", &["FigCraft Missing Report"]);
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    let mut report =
        Report::from_result("file.open", &json!({}), &json!({"warnings": ["Synthetic note"], "summary": {"name": "Synthetic"}})).unwrap();
    report.uid = u.app.session.ds().unwrap().uid;
    u.app.ui.import_report = Some(report);
    u.frame(vec![]);
    assert_eq!(listed(&u), Value::Null, "the import report comes first");
    u.app.ui.import_report = None;
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["family"], "FigCraft Missing Report");
}

#[test]
fn text_menu_shows_the_window_for_the_file_in_front_even_with_nothing_missing() {
    assert!(fonts_indexed());
    let mut u = Ui::new(Session::new());
    assert!(u.app.run("text.missingFonts", json!({})).is_some());
    assert_eq!(listed(&u), json!({"families": [], "indexing": false, "consent": null}));
    u.frame(vec![]);
    let shown = u.frame_output(vec![]).shapes;
    assert!(crate::import_report_tests::shown_texts(shown).iter().any(|t| t == "All the fonts this file uses are installed"));
    let escape =
        vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    u.frame(escape);
    assert_eq!(listed(&u), Value::Null, "Escape closes it");
}

#[test]
fn asked_for_before_the_fonts_are_indexed_it_lists_them_once_they_are() {
    assert!(fonts_indexed());
    let path = saved("indexing", &["FigCraft Missing Indexing"]);
    let mut u = Ui::new(Session::new());
    u.app.run("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    // As Text ▸ Missing fonts leaves it while the startup scan is still running.
    let uid = u.app.session.ds().unwrap().uid;
    u.app.ui.missing_fonts = Some(crate::missing_fonts::Shown::new(uid, Vec::new(), true));
    u.frame(vec![]);
    let family = json!({"family": "FigCraft Missing Indexing", "layers": 2, "source": null, "shownIn": stand_in("FigCraft Missing Indexing")});
    assert_eq!(listed(&u), json!({"families": [family], "indexing": false, "consent": null}));
}

#[test]
fn placing_images_or_clearing_recents_does_not_bring_it_back() {
    assert!(fonts_indexed());
    let path = saved("place", &["FigCraft Missing Place"]);
    let svg = std::env::temp_dir().join(format!("figcraft-missing-fonts-place-{}.svg", std::process::id()));
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#).unwrap();
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["family"], "FigCraft Missing Place");
    u.app.ui.missing_fonts = None;
    // A placed SVG, the same file opened again (it only comes to the front), Clear recent.
    assert!(u.app.run_user("file.import", json!({"path": svg.to_string_lossy()})).is_some());
    assert!(u.app.run_user("file.open", json!({"path": path})).is_some());
    u.app.run_user("file.openRecent", json!({"clear": true}));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(&svg).unwrap();
    u.frame(vec![]);
    assert!(u.app.ui.font_checks.is_empty());
    assert_eq!(listed(&u), Value::Null);
}

/// The middle of the button labelled `label` in the window, from the AccessKit tree.
pub(crate) fn click_button(u: &mut Ui, label: &str) {
    click_button_now(u, label);
    u.frame(vec![]);
}

/// [`click_button`] without the frame after the click: the next frame's input is the first the click's pass decides.
pub(crate) fn click_button_now(u: &mut Ui, label: &str) {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let node = update.nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some(label)).unwrap_or_else(|| panic!("no {label:?} button"));
    let b = node.bounds().unwrap();
    let at = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    u.button(at, true);
    u.button(at, false);
}

#[test]
fn a_family_the_font_store_has_offers_download_and_asks_before_any_download() {
    // A store folder of the tests' own, where downloading was never turned on.
    figcraft_engine::fonts::download::use_store_dir(std::env::temp_dir().join(format!("figcraft-ui-font-store-{}", std::process::id())));
    assert!(fonts_indexed());
    let Some(store) = ["Lato", "Merriweather"].into_iter().find(|f| !figcraft_text::has_family(f)) else {
        eprintln!("skipped: these fonts are installed");
        return;
    };
    let path = saved("download", &["FigCraft Missing Download", store]);
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    u.frame(vec![]);
    assert_eq!(
        listed(&u)["families"],
        json!([
            {"family": "FigCraft Missing Download", "layers": 2, "source": null, "shownIn": stand_in("FigCraft Missing Download")},
            {"family": store, "layers": 1, "source": "Google Fonts", "shownIn": stand_in(store)}
        ])
    );
    let shown = crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes);
    assert_eq!(shown.iter().filter(|t| *t == "Download").count(), 1, "only the family the store has: {shown:?}");

    click_button(&mut u, "Download");
    assert_eq!(listed(&u)["consent"], store, "downloading is off: the user is asked first");
    let shown = crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes);
    assert!(shown.iter().any(|t| t == "Allow downloading fonts?"), "{shown:?}");
    assert!(figcraft_engine::fonts::downloads().is_empty(), "nothing downloads before the user allows it");

    click_button(&mut u, "Not now");
    assert_eq!(listed(&u)["consent"], Value::Null);
    assert!(!figcraft_engine::fonts::downloads_allowed() && figcraft_engine::fonts::downloads().is_empty());
}

#[test]
fn picking_a_font_the_store_has_opens_the_window_on_its_download() {
    figcraft_engine::fonts::download::use_store_dir(std::env::temp_dir().join(format!("figcraft-ui-font-store-{}", std::process::id())));
    assert!(fonts_indexed());
    let Some(store) = ["Bungee Shade", "Merriweather", "Lato"].into_iter().find(|f| !figcraft_text::has_family(f)) else {
        eprintln!("skipped: these fonts are installed");
        return;
    };
    let mut u = Ui::new(Session::new());
    u.app.run("text.create", json!({"text": "Hamburgefonstiv", "props": {"fontFamily": "FigCraft Missing Pick"}}));
    // A family the store doesn't have, or one that is installed, opens nothing.
    crate::missing_fonts::fetch(&mut u.app, "FigCraft Missing Pick");
    if let Some(installed) = figcraft_text::family_names().first() {
        crate::missing_fonts::fetch(&mut u.app, installed);
    }
    assert_eq!(listed(&u), Value::Null);

    u.app.run("text.style", json!({"fontFamily": store}));
    crate::missing_fonts::fetch(&mut u.app, store);
    assert_eq!(listed(&u)["consent"], store, "downloading is off: the user is asked first");
    assert!(listed(&u)["families"].as_array().unwrap().iter().any(|f| f["family"] == store));
    assert!(figcraft_engine::fonts::downloads().is_empty(), "nothing downloads before the user allows it");
}

/// A font here whose face has a version and a PostScript name, or `None` (the test is skipped).
fn identified_font() -> Option<(String, String, figcraft_text::FaceIdentity)> {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return None;
    }
    let found = figcraft_text::family_names().into_iter().find_map(|family| {
        figcraft_text::family_styles(&family).into_iter().find_map(|style| {
            let id = figcraft_text::face_identity(&family, &style).filter(|i| i.version.is_some() && i.postscript.is_some())?;
            Some((family.clone(), style, id))
        })
    });
    if found.is_none() {
        eprintln!("skipped: no font with a version and a PostScript name");
    }
    found
}

/// Opens (as the user does) a file with text in `family` `style` whose font record is `record`,
/// and returns the open window's listing and the texts it shows.
fn opened_with_record(name: &str, family: &str, style: &str, record: figcraft_doc::FontRecord) -> (Value, Vec<String>) {
    let mut s = Session::new();
    s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 0, "props": {"fontFamily": family, "fontStyle": style}})).unwrap();
    let mut doc = s.doc().unwrap().clone();
    doc.fonts = vec![record];
    let path = std::env::temp_dir().join(format!("figcraft-missing-fonts-{name}-{}.figcraft", std::process::id()));
    figcraft_format::save_file(&doc, &path, None).unwrap();
    let mut u = Ui::new(Session::new());
    u.app.run_user("file.open", json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    u.frame(vec![]);
    let listing = listed(&u);
    u.frame(vec![]);
    (listing, crate::import_report_tests::shown_texts(u.frame_output(vec![]).shapes))
}

/// #1025: a font installed in another version than the file recorded when it was saved is listed
/// under its own heading (the text draws, but may wrap or space differently).
#[test]
fn a_font_installed_in_another_version_than_the_file_was_saved_with_is_listed() {
    let Some((family, style, _)) = identified_font() else { return };
    let record = figcraft_doc::FontRecord { version: Some("FigCraft test version".into()), ..figcraft_doc::FontRecord::named(&family, &style) };
    // Nothing is missing, but opening the file still shows the window.
    let (listing, shown) = opened_with_record("versions", &family, &style, record);
    assert_eq!(listing["families"], json!([]));
    assert_eq!(listing["otherVersions"], json!([{"family": family, "style": style}]));
    assert!(shown.iter().any(|t| t == "Other versions installed"), "{shown:?}");
}

/// The row names the field that differs: another face of the same version shows both faces'
/// PostScript names, not the one version twice.
#[test]
fn another_face_of_the_same_version_shows_its_postscript_names() {
    let Some((family, style, here)) = identified_font() else { return };
    let record = figcraft_doc::FontRecord {
        version: here.version.clone(),
        postscript: Some("FigCraftTest-Other".into()),
        ..figcraft_doc::FontRecord::named(&family, &style)
    };
    let (_, shown) = opened_with_record("faces", &family, &style, record);
    let here_ps = here.postscript.unwrap();
    assert!(shown.iter().any(|t| t.contains("FigCraftTest-Other") && t.contains(&here_ps)), "{shown:?}");
}

/// The open window names the stand-in a missing family draws in after it changes, also when no
/// layer changes size (a fixed-size text box).
#[test]
fn the_open_window_follows_a_changed_stand_in() {
    if !fonts_indexed() {
        eprintln!("skipped: system fonts opted out");
        return;
    }
    let family = "FigCraft Missing Window Stand-in";
    let Some(target) = figcraft_text::family_names().into_iter().find(|f| figcraft_text::stand_in_family(family, "Regular").as_deref() != Some(f))
    else {
        eprintln!("skipped: no second font on this machine");
        return;
    };
    let mut s = Session::new();
    let id = s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 0, "props": {"fontFamily": family}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    if let figcraft_doc::NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(figcraft_doc::NodeId(id)).unwrap().kind {
        t.auto_resize = figcraft_doc::TextAutoResize::None;
    }
    let mut u = Ui::new(s);
    u.app.run("text.missingFonts", json!({}));
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["shownIn"], stand_in(family));
    u.app.run("text.standIn", json!({"family": family, "use": [target]}));
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["shownIn"], json!([target]));
    u.app.run("text.clearStandIn", json!({"family": family}));
    u.frame(vec![]);
    assert_eq!(listed(&u)["families"][0]["shownIn"], stand_in(family));
}
