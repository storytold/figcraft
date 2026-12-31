//! Replace in the Missing fonts window: the family picked takes the missing one's place, and the
//! window lists what is still missing.

use figcraft_engine::Session;
use serde_json::json;

use super::{Clicks, act};
use crate::layers_drag_tests::Ui;

/// An installed family, once the installed fonts are indexed (as the desktop app does at startup).
fn installed() -> Option<String> {
    figcraft_text::scan_system_fonts();
    figcraft_text::family_names().into_iter().next()
}

fn listed(u: &Ui) -> Vec<String> {
    let shown = u.app.inspect()["missingFonts"]["families"].clone();
    shown.as_array().into_iter().flatten().map(|f| f["family"].as_str().unwrap_or_default().to_string()).collect()
}

#[test]
fn replacing_a_family_takes_it_off_the_list_in_one_undo_step() {
    let Some(to) = installed() else {
        eprintln!("skipped: no fonts on this machine");
        return;
    };
    let mut u = Ui::new(Session::new());
    for (i, family) in ["FigCraft Missing Swap", "FigCraft Missing Stay"].into_iter().enumerate() {
        u.app.run("text.create", json!({"text": "Hamburgefonstiv", "x": 0, "y": 40 * i, "props": {"fontFamily": family}}));
    }
    assert!(u.app.run("text.missingFonts", json!({})).is_some());
    u.frame(vec![]);
    assert_eq!(listed(&u), ["FigCraft Missing Stay", "FigCraft Missing Swap"]);
    let shown = u.frame_output(vec![]).shapes;
    assert_eq!(crate::import_report_tests::shown_texts(shown).iter().filter(|t| *t == "Replace…").count(), 2, "a Replace on each row");

    act(&mut u.app, Clicks { replace: Some(("FigCraft Missing Swap".into(), to.clone())), ..Clicks::default() });
    assert_eq!(listed(&u), ["FigCraft Missing Stay"], "the window lists what is still missing");
    let used: Vec<String> = u.app.session.execute("text.usedFonts", &json!({})).unwrap()["fonts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["family"].as_str().unwrap().to_string())
        .collect();
    assert!(used.contains(&to) && !used.iter().any(|f| f == "FigCraft Missing Swap"), "{used:?}");

    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(listed(&u), ["FigCraft Missing Stay", "FigCraft Missing Swap"], "one undo brings it back to the window");
}

#[test]
fn clicking_a_filtered_replacement_updates_both_layers() {
    let Some(to) = installed() else { return };
    let mut u = Ui::new(Session::new());
    for text in ["1", "100"] {
        u.app.run("text.create", json!({"text": text, "x": 0, "y": 0, "props": {"fontFamily": "FigCraft Missing Click"}}));
    }
    u.app.run("text.missingFonts", json!({}));
    crate::missing_fonts_tests::click_button(&mut u, "Replace…");
    u.frame(vec![egui::Event::Text(to.clone())]);
    crate::missing_fonts_tests::click_button(&mut u, &to);
    assert!(listed(&u).is_empty());
    let after = u.app.session.execute("text.usedFonts", &json!({})).unwrap();
    assert!(after["fonts"].as_array().unwrap().iter().any(|f| f["family"] == to));
    u.app.run("edit.undo", json!({}));
    u.frame(vec![]);
    assert_eq!(u.app.inspect()["missingFonts"]["families"][0]["layers"], 2);
}

/// Searches a picker for `query` and presses Enter: the family it picks.
fn search_and_enter(installed_only: bool, query: &str) -> Option<String> {
    let ctx = egui::Context::default();
    let field = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 24.0));
    let frame = |events: Vec<egui::Event>| {
        let mut picked = None;
        let mut shown = ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
            let resp = ui.interact(field, egui::Id::unique("replace_field"), egui::Sense::click());
            let pick = if installed_only {
                crate::typography::installed_font_picker(ui, &resp, None, 240.0)
            } else {
                crate::typography::font_picker(ui, &resp, None, 240.0, None, |_| false)
            };
            picked = pick.and_then(|p| p.picked);
        });
        shown.textures_delta.clear();
        picked
    };
    let button =
        |pressed| egui::Event::PointerButton { pos: field.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    frame(vec![]);
    frame(vec![egui::Event::PointerMoved(field.center())]);
    frame(vec![button(true)]);
    frame(vec![button(false)]);
    frame(vec![egui::Event::Text(query.to_string())]);
    let enter = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
    frame(vec![enter])
}

#[test]
fn the_replace_menu_offers_installed_fonts_only() {
    figcraft_text::scan_system_fonts();
    let installed: Vec<String> = figcraft_text::family_names().into_iter().map(|f| f.to_lowercase()).collect();
    // A family the font store has, with no installed family named like it.
    let Some(store) = figcraft_engine::fonts::downloadable("").into_iter().find(|f| !installed.iter().any(|i| i.contains(&f.to_lowercase()))) else {
        eprintln!("skipped: the font store offers nothing here");
        return;
    };
    assert_eq!(search_and_enter(false, &store).as_deref(), Some(store.as_str()), "the font menu offers it to download");
    assert_eq!(search_and_enter(true, &store), None, "the Replace menu doesn't");
}

#[test]
fn flatpak_recovery_is_offered_only_when_a_missing_family_can_be_downloaded() {
    let ctx = egui::Context::default();
    let family = super::Missing { family: "Test family".into(), layers: 1, source: Some("Font store".into()), shown_in: vec![] };
    let mut shown = super::Shown::new(1, vec![family], false);
    let hint = |shown: &super::Shown| {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            super::body(ui, &super::Tokens::get(&ctx), shown);
        });
        out.textures_delta.clear();
        crate::import_report_tests::shown_texts(out.shapes).iter().any(|text| text.contains("Flatpak") && text.contains("Download"))
    };
    shown.flatpak = false;
    assert!(!hint(&shown));
    shown.flatpak = true;
    assert!(hint(&shown));
    assert_eq!(shown.inspect()["flatpakRecovery"], true);
    shown.indexing = true;
    assert!(!hint(&shown));
    shown.indexing = false;
    shown.families[0].source = None;
    assert!(shown.inspect().get("flatpakRecovery").is_none());
    assert!(!hint(&shown));
}
