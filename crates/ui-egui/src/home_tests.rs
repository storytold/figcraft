//! The home screen, drawn headless: the Templates grid (opened by click and by keyboard, searched,
//! filtered, its empty state, its names for screen readers, thumbnails cached per theme and no
//! frames once they are in), the first-run row (only without recent files) and the Getting
//! started card (closed, kept closed, and brought back from the Help menu).

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape};
use figcraft_engine::Session;
use figcraft_engine::online::OnlineFile;
use figcraft_engine::templates::TEMPLATES;
use serde_json::json;

use crate::home::{Section, cached_thumbnails};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center, texts};

/// The app as a first run finds it: no documents, no recent files.
fn first_run() -> Ui {
    Ui::new(Session::empty())
}

fn shapes(u: &mut Ui) -> Vec<Shape> {
    flat(&u.frame_output(vec![]).shapes)
}

/// Enough frames for every thumbnail in view (they render one a frame) and what follows a click,
/// then until every recent file has been looked at: the reader is a thread of its own, and until it
/// answers a file's card is a skeleton without its name (on a loaded machine, 12 frames weren't
/// always enough, #351).
fn settle(u: &mut Ui) -> Vec<Shape> {
    for _ in 0..12 {
        u.frame(vec![]);
    }
    for _ in 0..400 {
        let files = u.app.inspect()["homeRecents"]["files"].as_array().cloned().unwrap_or_default();
        if files.iter().all(|f| !f["exists"].is_null()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        u.frame(vec![]);
    }
    shapes(u)
}

fn click(u: &mut Ui, p: Pos2) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

fn press(u: &mut Ui, key: Key) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
}

fn templates_tab(u: &mut Ui) -> Vec<Shape> {
    let s = shapes(u);
    click(u, text_center(&s, "Templates"));
    assert_eq!(u.app.ui.home_view.section, Section::Templates);
    settle(u)
}

#[test]
fn the_sidebar_has_recents_online_and_templates_and_no_placeholders() {
    let mut u = first_run();
    let s = shapes(&mut u);
    assert!(has_text(&s, "Recents") && has_text(&s, "Online") && has_text(&s, "Templates"));
    assert!(!has_text(&s, "Drafts") && !has_text(&s, "Community"));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes: Vec<_> = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes.into_iter().map(|(_, n)| n).collect();
    let tab = |label: &str| nodes.iter().find(|n| n.role() == Role::Tab && n.label() == Some(label)).unwrap_or_else(|| panic!("no tab {label}"));
    assert_eq!((tab("Recents").is_selected(), tab("Online").is_selected(), tab("Templates").is_selected()), (Some(true), Some(false), Some(false)));
    // In reading order: Recents, Online, Templates.
    let top = |label: &str| tab(label).bounds().unwrap().y0;
    assert!(top("Recents") < top("Online") && top("Online") < top("Templates"));
    // Each is clicked into, and `ui.inspect` and `ui.set {homeSection}` name them the same way.
    for (label, section) in [("Online", Section::Online), ("Templates", Section::Templates), ("Recents", Section::Recents)] {
        let s = shapes(&mut u);
        click(&mut u, text_center(&s, label));
        assert_eq!(u.app.ui.home_view.section, section);
        let inspect = u.app.inspect();
        assert_eq!(inspect["homeSection"], section.id());
        assert_eq!(inspect["online"]["open"], section == Section::Online);
        assert_eq!(Section::parse(section.id()), Some(section));
    }
    assert_eq!(Section::parse("drafts"), None);
    // The Online section is the online files' own.
    u.app.ui.home_view.section = Section::Online;
    let s = settle(&mut u);
    assert!(has_text(&s, "Online files") && !has_text(&s, "Getting started") && !has_text(&s, "Start from a template"));
}

#[test]
fn the_templates_grid_shows_every_template_and_a_click_opens_a_new_document() {
    let mut u = first_run();
    let s = templates_tab(&mut u);
    for t in TEMPLATES {
        assert!(has_text(&s, t.name), "{}", t.name);
    }
    assert!(has_text(&s, "Apps · 390 × 844"), "the kind and size tag");
    assert_eq!(cached_thumbnails(&u.ctx, false).len(), TEMPLATES.len(), "every card has its picture");
    click(&mut u, text_center(&s, "Dashboard"));
    assert_eq!(u.app.session.docs.len(), 1);
    let ds = u.app.session.ds().unwrap();
    assert_eq!(ds.doc.name, "Dashboard");
    assert!(ds.path.is_none() && !ds.is_dirty(), "a new, untitled-on-disk document");
    assert!(!u.app.ui.home, "and the editor shows it");
    // Again: another document, the first untouched.
    let before = u.app.session.docs[0].doc.clone();
    u.app.ui.home = true;
    let s = settle(&mut u);
    // (Its tag: the name is also on the open document's tab now.)
    click(&mut u, text_center(&s, "Apps · 1440 × 960"));
    assert_eq!(u.app.session.docs.len(), 2);
    assert!(std::sync::Arc::ptr_eq(&u.app.session.docs[0].doc, &before));
}

#[test]
fn cards_are_reached_with_tab_named_for_screen_readers_and_opened_with_enter() {
    let mut u = first_run();
    templates_tab(&mut u);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes: Vec<_> = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes.into_iter().map(|(_, n)| n).collect();
    for t in TEMPLATES {
        let name = format!("{}: {}", t.name, t.description);
        assert!(nodes.iter().any(|n| n.role() == Role::Button && n.label() == Some(name.as_str())), "no button named {name:?}");
    }
    assert!(nodes.iter().any(|n| n.label() == Some("Search templates")));
    // Tab walks the controls; the first card it reaches opens with Enter.
    let mut reached = false;
    for _ in 0..40 {
        press(&mut u, Key::Tab);
        if crate::a11y::focused_name(&u.ctx).starts_with("Mobile app: ") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached the first card");
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().name, "Mobile app");
    assert!(!u.app.ui.home);
}

#[test]
fn search_and_kind_filter_the_grid_and_nothing_found_offers_a_way_back() {
    let mut u = first_run();
    templates_tab(&mut u);
    u.app.ui.home_view.query = "icon".into();
    let s = settle(&mut u);
    assert!(has_text(&s, "Icon set starter") && !has_text(&s, "Dashboard"));
    // Descriptions and kinds match too, whatever the case.
    u.app.ui.home_view.query = "  PROTOTYPE ".into();
    let s = settle(&mut u);
    assert!(has_text(&s, "Mobile app") && !has_text(&s, "Landing page"));
    u.app.ui.home_view.query.clear();
    let s = settle(&mut u);
    click(&mut u, text_center(&s, "Websites"));
    let s = settle(&mut u);
    assert!(has_text(&s, "Landing page") && !has_text(&s, "Mobile app") && !has_text(&s, "Icon set starter"));
    u.app.ui.home_view.query = "zzz".into();
    let s = settle(&mut u);
    assert!(has_text(&s, "No templates match your search"));
    assert!(TEMPLATES.iter().all(|t| !has_text(&s, t.name)));
    click(&mut u, text_center(&s, "Show all templates"));
    let s = settle(&mut u);
    assert!(u.app.ui.home_view.query.is_empty() && u.app.ui.home_view.kind.is_none());
    assert!(TEMPLATES.iter().all(|t| has_text(&s, t.name)));
}

#[test]
fn typing_in_the_search_field_filters() {
    let mut u = first_run();
    let s = templates_tab(&mut u);
    let field = text_center(&s, "Search templates");
    click(&mut u, field);
    u.frame(vec![Event::Text("slides".into())]);
    let s = settle(&mut u);
    assert_eq!(u.app.ui.home_view.query, "slides");
    assert!(has_text(&s, "Presentation slides") && !has_text(&s, "Dashboard"));
    assert!(u.app.session.docs.is_empty(), "typing opens nothing");
}

#[test]
fn home_search_finds_known_files_and_opens_an_existing_tab() {
    let mut session = Session::new();
    session.execute("file.rename", &json!({"name": "North Trail"})).unwrap();
    session.docs[0].path = Some("C:/designs/North Trail.figcraft".into());
    session.prefs.recent_files =
        vec!["C:/designs/North Trail.figcraft".into(), "C:/designs/South Trail.figcraft".into(), "C:/designs/Other.figcraft".into()];
    session.prefs.online_files.push(OnlineFile {
        server: "wss://share.example/".into(),
        file: "trail".into(),
        name: "Trail Live".into(),
        owner: "test-only-secret".into(),
        ..OnlineFile::default()
    });
    let mut u = Ui::new(session);
    u.app.ui.home = true;
    u.app.ui.home_view.file_query = "  TRAIL  ".into();
    let s = settle(&mut u);
    assert!(has_text(&s, "Search results"));
    assert!(has_text(&s, "North Trail") && has_text(&s, "South Trail") && has_text(&s, "Trail Live"));
    assert!(!has_text(&s, "Other") && !has_text(&s, "test-only-secret"));
    assert_eq!(texts(&s).iter().filter(|(name, pos, _)| name == "North Trail" && pos.y > 90.0).count(), 1, "an open file is not repeated in recents");
    assert_eq!(u.app.inspect()["homeSearch"], "  TRAIL  ");

    u.app.ui.home_view.file_query = "nothing matches".into();
    let s = shapes(&mut u);
    assert!(has_text(&s, "No files or templates match your search"));
    assert!(!has_text(&s, "Trail Live") && !has_text(&s, "South Trail"));
    assert!(!texts(&s).iter().any(|(name, pos, _)| name == "North Trail" && pos.y > 90.0));

    u.app.ui.home_view.file_query = "north".into();
    let s = shapes(&mut u);
    click(&mut u, text_center(&s, "North Trail"));
    assert!(!u.app.ui.home, "choosing an open result shows its editor tab");
    assert_eq!(u.app.session.docs.len(), 1);
}

#[test]
fn home_search_finds_current_text_on_other_pages_once_per_design() {
    let mut session = Session::new();
    session.execute("file.rename", &json!({"name": "Wireframes"})).unwrap();
    let first = session.page().unwrap();
    session.execute("page.add", &json!({})).unwrap();
    let labels = ["Visit Maple Harbor", "Maple Harbor map"]
        .map(|text| session.execute("node.create", &json!({"type": "text", "text": text})).unwrap()["id"].clone());
    session.execute("page.select", &json!({"id": first})).unwrap();
    session.execute("file.new", &json!({"name": "Other tab"})).unwrap();
    let mut u = Ui::new(session);
    u.app.ui.home = true;
    u.app.ui.home_view.file_query = "  MAPLE harbor  ".into();
    let s = settle(&mut u);
    let rows: Vec<_> = texts(&s).into_iter().filter(|(name, pos, _)| name == "Wireframes" && pos.y > 90.0).collect();
    assert_eq!(rows.len(), 1);
    let (_, pos, size) = rows[0];
    click(&mut u, pos + size / 2.0);
    assert!(!u.app.ui.home);
    assert_eq!(u.app.session.active, 0);
    assert_eq!(u.app.session.docs.len(), 2);

    for id in labels {
        u.app.run("text.set", json!({"id": id, "characters": "Cedar Cove"})).unwrap();
    }
    u.app.ui.home = true;
    u.app.ui.home_view.file_query = "maple harbor".into();
    assert!(has_text(&shapes(&mut u), "No files or templates match your search"));
    u.app.ui.home_view.file_query = "cedar cove".into();
    assert!(has_text(&shapes(&mut u), "Open files"));
}

/// Text kept only in the library store (an imported component on no canvas) doesn't find its design;
/// once it is on a page, the design is listed once.
#[test]
fn home_search_skips_text_held_only_in_the_library_store() {
    let mut session = Session::new();
    session.execute("file.rename", &json!({"name": "Wireframes"})).unwrap();
    session.execute("page.add", &json!({})).unwrap();
    let second = session.page().unwrap();
    let label = session.execute("node.create", &json!({"type": "text", "text": "Juniper Quay"})).unwrap();
    let label = figcraft_engine::params::id_of(&label["id"]).unwrap();
    let doc = session.doc_mut().unwrap();
    let store = doc.ensure_library_store();
    doc.reparent(label, store, None).unwrap();
    let mut u = Ui::new(session);
    u.app.ui.home = true;
    u.app.ui.home_view.file_query = "juniper quay".into();
    assert!(has_text(&settle(&mut u), "No files or templates match your search"));

    u.app.session.doc_mut().unwrap().reparent(label, second, None).unwrap();
    let s = shapes(&mut u);
    assert_eq!(texts(&s).into_iter().filter(|(name, pos, _)| name == "Wireframes" && pos.y > 90.0).count(), 1);
}

#[test]
fn home_search_shows_a_saved_files_preview() {
    let dir = std::env::temp_dir().join(format!("figcraft-home-search-preview-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Search preview.figcraft");
    let image = image::RgbaImage::from_pixel(64, 32, image::Rgba([30, 140, 210, 255]));
    let mut png = Vec::new();
    image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let doc = figcraft_doc::Document::new("Search preview");
    std::fs::write(&path, figcraft_format::save_bytes(&doc, Some(&png)).unwrap()).unwrap();

    let mut session = Session::empty();
    session.prefs.recent_files.push(path.to_string_lossy().into_owned());
    let mut u = Ui::new(session);
    u.app.ui.home_view.file_query = "Search preview".into();
    for _ in 0..400 {
        u.frame(vec![]);
        if u.app.inspect()["homeRecents"]["files"][0]["picture"] == "picture" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let s = shapes(&mut u);
    assert!(has_text(&s, "Search preview"));
    assert!(s.iter().any(|s| matches!(s, Shape::Mesh(m) if m.texture_id != egui::TextureId::default())), "the saved preview is drawn");
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(dir);
}

#[test]
fn home_search_field_filters_as_typed_and_a_section_click_clears_it() {
    let mut u = first_run();
    u.app.session.prefs.recent_files = vec!["C:/designs/Glacier.figcraft".into(), "C:/designs/Forest.figcraft".into()];
    let s = shapes(&mut u);
    click(&mut u, text_center(&s, "Search files and templates"));
    u.frame(vec![Event::Text("glacier".into())]);
    let s = settle(&mut u);
    assert_eq!(u.app.ui.home_view.file_query, "glacier");
    assert!(has_text(&s, "Glacier") && !has_text(&s, "Forest"));
    click(&mut u, text_center(&s, "Recents"));
    assert!(u.app.ui.home_view.file_query.is_empty());
    let s = shapes(&mut u);
    assert!(has_text(&s, "Forest"));
    // Escape in the field clears the search too.
    click(&mut u, text_center(&s, "Search files and templates"));
    u.frame(vec![Event::Text("forest".into())]);
    assert_eq!(u.app.ui.home_view.file_query, "forest");
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(u.app.ui.home_view.file_query.is_empty(), "Escape clears the search");
}

/// A search keeps what the recent files it doesn't match know: back from it, their pictures and
/// the selection are still there (nothing is read again).
#[test]
fn a_search_keeps_the_other_recent_files_pictures_and_the_selection() {
    let dir = std::env::temp_dir().join(format!("figcraft-home-search-cache-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 140, 210, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let paths: Vec<String> = ["Alpine", "Basin"]
        .into_iter()
        .map(|name| {
            let path = dir.join(format!("{name}.figcraft"));
            std::fs::write(&path, figcraft_format::save_bytes(&figcraft_doc::Document::new(name), Some(&png)).unwrap()).unwrap();
            path.to_string_lossy().into_owned()
        })
        .collect();
    let mut session = Session::empty();
    session.prefs.recent_files = paths.clone();
    let mut u = Ui::new(session);
    let pictures = |u: &mut Ui| -> Vec<serde_json::Value> {
        u.app.inspect()["homeRecents"]["files"].as_array().unwrap().iter().map(|f| f["picture"].clone()).collect()
    };
    for _ in 0..400 {
        u.frame(vec![]);
        if pictures(&mut u).iter().all(|p| p == "picture") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(pictures(&mut u).iter().all(|p| p == "picture"), "both pictures are in");
    u.app.ui.home_view.recents.selected = Some(paths[1].clone());
    u.app.ui.home_view.file_query = "alpine".into();
    let s = shapes(&mut u);
    assert!(has_text(&s, "Alpine") && !has_text(&s, "Basin"));
    u.app.ui.home_view.file_query.clear();
    u.frame(vec![]);
    assert!(pictures(&mut u).iter().all(|p| p == "picture"), "no picture is read again");
    assert_eq!(u.app.ui.home_view.recents.selected.as_deref(), Some(paths[1].as_str()), "the selection stays");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn home_search_includes_templates_and_opens_a_matching_card() {
    let mut u = first_run();
    u.app.ui.home_view.file_query = "MOBILE".into();
    let s = settle(&mut u);
    assert!(has_text(&s, "Templates") && has_text(&s, "Mobile app"));
    assert!(!has_text(&s, "Dashboard"));
    click(&mut u, text_center(&s, "Mobile app"));
    assert_eq!(u.app.session.doc().unwrap().name, "Mobile app");
    assert!(!u.app.ui.home);
}

#[test]
fn empty_home_search_can_browse_all_templates() {
    let mut u = first_run();
    u.app.ui.home_view.file_query = "no such design".into();
    let s = shapes(&mut u);
    assert!(has_text(&s, "No files or templates match your search"));
    click(&mut u, text_center(&s, "Show all templates"));
    assert!(u.app.ui.home_view.file_query.is_empty());
    assert_eq!(u.app.ui.home_view.section, Section::Templates);
    assert!(has_text(&settle(&mut u), "Dashboard"));
}

#[test]
fn thumbnails_are_cached_per_theme() {
    let mut u = first_run();
    templates_tab(&mut u);
    assert_eq!(cached_thumbnails(&u.ctx, false).len(), TEMPLATES.len());
    assert!(cached_thumbnails(&u.ctx, true).is_empty());
    u.app.session.prefs.theme = "dark".into();
    settle(&mut u);
    assert_eq!(cached_thumbnails(&u.ctx, true).len(), TEMPLATES.len(), "the dark theme's pictures");
    assert_eq!(cached_thumbnails(&u.ctx, false).len(), TEMPLATES.len(), "the light ones are kept");
}

#[test]
fn the_home_screen_draws_no_frames_once_its_thumbnails_are_in() {
    let (mut h, _) = crate::live_tests::Harness::new();
    h.app.ui.home = true;
    for tab in [Section::Templates, Section::Online, Section::Recents] {
        h.app.ui.home_view.section = tab;
        h.frames(60);
        let (_, delay) = h.frame(vec![]);
        assert!(delay >= std::time::Duration::from_secs(1), "{tab:?} asks for a frame in {delay:?}: {:?}", h.ctx.repaint_causes());
    }
    assert_eq!(cached_thumbnails(&h.ctx, false).len(), TEMPLATES.len());
}

#[test]
fn a_first_run_offers_templates_on_recents_and_recent_files_replace_them() {
    let mut u = first_run();
    let s = settle(&mut u);
    assert!(has_text(&s, "Start from a template"));
    let offered = TEMPLATES.iter().filter(|t| has_text(&s, t.name)).count();
    assert_eq!(offered, 4);
    assert!(!has_text(&s, "Recent files") && !has_text(&s, "Open files"));
    click(&mut u, text_center(&s, "See all templates"));
    assert_eq!(u.app.ui.home_view.section, Section::Templates);
    // From the row: a click opens it.
    u.app.ui.home_view.section = Section::Recents;
    let s = settle(&mut u);
    click(&mut u, text_center(&s, "Landing page"));
    assert_eq!(u.app.session.doc().unwrap().name, "Landing page");
    // With a recent file, the list shows in the row's place.
    u.app.ui.home = true;
    u.app.session.prefs.recent_files = vec!["/tmp/ridgeline.figcraft".into()];
    let s = settle(&mut u);
    assert!(has_text(&s, "Recent files") && has_text(&s, "ridgeline"));
    assert!(!has_text(&s, "Start from a template") && !has_text(&s, "See all templates"));
    assert!(has_text(&s, "Open files"), "the document opened from the template is listed");
}

#[test]
fn an_open_files_long_name_and_path_share_their_row_without_overlapping() {
    let name = "Quarterly planning: onboarding flow review with annotations and handoff notes";
    let long = "/Users/alex/Documents/Clients/Northwind Traders/2026 Website relaunch/Design reviews/Week 42/onboarding-flow-review.figcraft";
    let short = "/tmp/wireframes.figcraft";
    let mut s = Session::new();
    s.execute("file.rename", &json!({"name": name})).unwrap();
    s.docs[0].path = Some(long.into());
    s.execute("file.new", &json!({"name": "Wireframes"})).unwrap();
    s.docs[1].path = Some(short.into());
    let mut u = Ui::new(s);
    u.app.ui.home = true;
    u.app.session.prefs.getting_started_dismissed = true;
    let s = settle(&mut u);
    assert!(has_text(&s, "Open files"));
    // A row that fits shows its name and path in full.
    assert!(has_text(&s, "Wireframes") && has_text(&s, short));
    // One that doesn't: the name, then the end of its path, side by side.
    let all = texts(&s);
    let rect = |(_, p, size): &(String, Pos2, egui::Vec2)| Rect::from_min_size(*p, *size);
    let detail = all.iter().find(|(t, _, _)| t.ends_with("/onboarding-flow-review.figcraft")).expect("the path");
    let detail_rect = rect(detail);
    let shown_name =
        all.iter().find(|e| e.0.starts_with('Q') && (rect(e).center().y - detail_rect.center().y).abs() < 2.0).expect("the name on the path's row");
    let name_rect = rect(shown_name);
    assert!(shown_name.0.starts_with("Quarterly planning: onboarding") && shown_name.0.ends_with('…'), "{:?}", shown_name.0);
    assert!(name_rect.max.x + 12.0 <= detail_rect.min.x, "{:?} {name_rect:?} overlaps {:?} {detail_rect:?}", shown_name.0, detail.0);
    assert!(detail.0.starts_with('…') && long.ends_with(detail.0.trim_start_matches('…')), "{:?}", detail.0);
    // Hovered, the row shows them in full.
    u.frame(vec![Event::PointerMoved(name_rect.center())]);
    for _ in 0..60 {
        u.frame(vec![]);
    }
    assert!(texts(&shapes(&mut u)).iter().any(|(t, _, _)| t.contains(long)), "no tooltip with the full path");
}

#[test]
fn the_getting_started_card_closes_stays_closed_and_comes_back_from_help() {
    let mut u = first_run();
    let s = settle(&mut u);
    assert!(has_text(&s, "Getting started"));
    for tip in ["Draw a frame", "Add auto layout", "Make a component", "Prototype", "Share with a code", "Export"] {
        assert!(has_text(&s, tip), "{tip}");
    }
    // Shortcuts come from the keymap.
    let key = crate::home::shortcut("layout.add").unwrap();
    assert!(has_text(&s, &key), "the auto layout shortcut {key:?}");
    // The close button is named, and closes the card.
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let close = nodes.iter().map(|(_, n)| n).find(|n| n.label().is_some_and(|l| l.starts_with("Hide these tips"))).expect("a named close button");
    let b = close.bounds().unwrap();
    click(&mut u, Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    assert!(u.app.session.prefs.getting_started_dismissed);
    let s = settle(&mut u);
    assert!(!has_text(&s, "Getting started") && !has_text(&s, "Draw a frame"));
    assert!(has_text(&s, "Start from a template"), "the rest of the screen stays");
    // The preference is kept with the others, so it stays closed next time.
    let kept: figcraft_engine::Prefs = serde_json::from_value(serde_json::to_value(&u.app.session.prefs).unwrap()).unwrap();
    assert!(kept.getting_started_dismissed);
    // Help ▸ Getting started: back on the home screen, from wherever.
    u.app.run("file.new", json!({}));
    u.app.ui.home = false;
    u.app.ui.home_view.section = Section::Templates;
    crate::menus::invoke(&mut u.app, "help.gettingStarted");
    assert!(u.app.ui.home && u.app.ui.home_view.section == Section::Recents && !u.app.session.prefs.getting_started_dismissed);
    assert!(has_text(&settle(&mut u), "Getting started"));
}

#[test]
fn the_file_menu_item_shows_the_templates() {
    let mut u = Ui::new(Session::new());
    u.app.ui.home = false;
    crate::menus::invoke(&mut u.app, "file.newFromTemplate");
    assert!(u.app.ui.home && u.app.ui.home_view.section == Section::Templates);
    assert_eq!(u.app.session.docs.len(), 1, "nothing opens until one is chosen");
    assert!(has_text(&settle(&mut u), "Wireframe kit"));
}

#[test]
fn tab_walks_the_sidebar_in_order_before_a_sections_controls() {
    let mut u = first_run();
    let mut names = Vec::new();
    for _ in 0..40 {
        press(&mut u, Key::Tab);
        let name = crate::a11y::focused_name(&u.ctx);
        if !name.is_empty() && names.last() != Some(&name) {
            names.push(name);
        }
    }
    let at = |name: &str| names.iter().position(|n| n == name).unwrap_or_else(|| panic!("Tab never reached {name:?}: {names:?}"));
    assert!(at("Recents") < at("Online") && at("Online") < at("Templates") && at("Templates") < at("Open file"), "{names:?}");
}

/// A temporary directory of its own for a test's files, removed with them when dropped.
struct Temp(std::path::PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("figcraft-home-drop-{}-{stamp}-{n}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Ok(files) = std::fs::read_dir(&self.0) {
            for file in files.flatten() {
                let _ = std::fs::remove_file(file.path());
            }
        }
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// A file dropped on the window, as the windowing backend hands it over (read from its path).
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// Drag `path` over the window (one frame: what it shows), then drop it (one frame).
fn drop_file(u: &mut Ui, path: &std::path::Path) -> Vec<Shape> {
    let hovered = egui::HoveredFile { path: Some(path.to_path_buf()), mime: String::new() };
    let hovering = flat(&u.frame_raw(egui::RawInput { hovered_files: vec![hovered], ..Default::default() }).shapes);
    let file: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path.to_path_buf()));
    u.frame_raw(egui::RawInput { dropped_files: vec![file], ..Default::default() });
    hovering
}

/// A file dropped with its contents but no file on disk (a virtual file from another app).
#[derive(Debug)]
struct DroppedBytes(std::path::PathBuf, Vec<u8>);

impl egui::DroppedFile for DroppedBytes {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Ok(self.1.clone())
    }
}

#[test]
fn dropping_a_file_without_one_on_disk_opens_it_as_a_new_unsaved_document() {
    let dir = Temp::new();
    let path = dir.path("virtual.svg");
    assert!(!path.exists());
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#.to_vec();
    let mut u = first_run();
    u.app.ui.home = true;
    let file: egui::DroppedFileHandle = std::sync::Arc::new(DroppedBytes(path.clone(), svg));
    u.frame_raw(egui::RawInput { dropped_files: vec![file], ..Default::default() });
    assert_eq!(u.app.ui.pending_opens.len(), 1);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    assert_eq!(u.app.ui.last_error, None);
    assert_eq!(u.app.session.docs.len(), 1, "the dropped contents open");
    assert_eq!(u.app.session.docs[0].path, None, "with no save path made up for them");
    assert!(u.app.session.docs[0].doc.nodes().any(|n| matches!(n.kind, figcraft_doc::NodeKind::Rectangle)), "the SVG's content");
    assert!(!u.app.ui.home, "and the editor shows it");
    assert!(!path.exists(), "nothing is written");
}

/// What a drop's read gives, once it has arrived.
type Arrival = std::rc::Rc<std::cell::RefCell<Option<Result<Vec<u8>, String>>>>;

/// A drop whose contents arrive later, as every drop in the browser does: pending until `arrived`
/// holds them.
fn later(arrived: &Arrival) -> crate::ReadFuture {
    let arrived = arrived.clone();
    Box::pin(std::future::poll_fn(move |_| match arrived.borrow_mut().take() {
        Some(bytes) => std::task::Poll::Ready(bytes),
        None => std::task::Poll::Pending,
    }))
}

#[test]
fn a_dropped_file_whose_contents_arrive_later_opens_once_they_do() {
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="red"/></svg>"#.to_vec();
    let arrived = std::rc::Rc::new(std::cell::RefCell::new(None));
    let mut u = first_run();
    u.app.ui.home = true;
    u.app.ui.pending_opens.push(crate::pending_open::PendingOpen {
        label: "Browser drop.svg".into(),
        params: json!({"name": "Browser drop.svg"}),
        command: "file.open",
        target: None,
        read: Some(later(&arrived)),
        opened: None,
    });
    // egui lays a new card out invisibly on its first frame.
    u.frame(vec![]);
    for _ in 0..5 {
        let s = flat(&u.frame_output(vec![]).shapes);
        assert!(has_text(&s, "Browser drop.svg"), "the card shows while the contents are read");
    }
    assert!(u.app.session.docs.is_empty(), "nothing opens before the contents arrive");
    *arrived.borrow_mut() = Some(Ok(svg));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    assert_eq!(u.app.ui.last_error, None);
    assert_eq!(u.app.session.docs.len(), 1, "the contents open");
    assert_eq!(u.app.session.docs[0].path, None);
    assert!(u.app.session.docs[0].doc.nodes().any(|n| matches!(n.kind, figcraft_doc::NodeKind::Rectangle)), "the SVG's content");
    assert!(!u.app.ui.home);
}

#[test]
fn a_dropped_file_that_cannot_be_read_says_so_and_opens_nothing() {
    let arrived = std::rc::Rc::new(std::cell::RefCell::new(Some(Err(crate::unreadable("Unreadable.figcraft")))));
    let mut u = first_run();
    u.app.ui.home = true;
    u.app.ui.pending_opens.push(crate::pending_open::PendingOpen {
        label: "Unreadable.figcraft".into(),
        params: json!({"name": "Unreadable.figcraft"}),
        command: "file.open",
        target: None,
        read: Some(later(&arrived)),
        opened: None,
    });
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    assert!(u.app.session.docs.is_empty());
    assert_eq!(u.app.ui.last_error.as_deref(), Some("Couldn't read Unreadable.figcraft."));
}

#[test]
fn dropping_a_native_file_on_the_home_screen_opens_it() {
    let dir = Temp::new();
    let path = dir.path("Dropped.figcraft");
    let mut saved = Session::new();
    saved.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    assert!(path.exists());
    let mut u = first_run();
    u.app.ui.home = true;
    let s = drop_file(&mut u, &path);
    assert!(has_text(&s, "Drop to open"), "dragging over the home screen says what a drop does");
    // The file waits behind its card, which is on screen before it opens.
    assert_eq!(u.app.ui.pending_opens.len(), 1);
    assert!(u.app.session.docs.is_empty(), "nothing opens in the frame of the drop");
    let s = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&s, "Opening as a new file") && has_text(&s, "Opening the file…") && has_text(&s, "Dropped.figcraft"), "the card shows");
    assert_eq!(u.app.ui.pending_opens.len(), 1);
    assert!(u.app.session.docs.is_empty(), "the card is drawn first");
    assert_eq!(u.app.inspect()["pendingOpens"], 1);
    u.frame(vec![]);
    assert!(u.app.ui.pending_opens.is_empty());
    assert_eq!(u.app.session.docs.len(), 1);
    assert_eq!(u.app.session.docs[0].path.as_deref(), Some(path.to_string_lossy().as_ref()));
    assert!(!u.app.ui.home, "and the editor shows it");
    assert!(u.app.ui.toast.as_ref().is_none_or(|t| !t.0.starts_with("Drop a")), "no turning away");
}

#[test]
fn dropping_a_native_file_on_canvas_keeps_its_receiving_document_after_tab_switch() {
    let dir = Temp::new();
    let path = dir.path("Canvas import.svg");
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#).unwrap();

    let mut session = Session::new();
    let target_uid = session.ds().unwrap().uid;
    let target_page = session.page().unwrap();
    let target_name = session.doc().unwrap().name.clone();
    session.execute("file.new", &json!({"name": "Other tab"})).unwrap();
    let other_uid = session.ds().unwrap().uid;
    session.active = 0;
    let mut u = Ui::new(session);
    u.app.ui.home = false;
    u.frame(vec![]);
    let pos = u.app.canvas.rect.center();
    let file: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path.clone()));
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files: vec![file], ..Default::default() });
    let pending = u.app.ui.pending_opens.first().unwrap();
    assert_eq!(pending.target.as_ref().map(|target| (target.uid, target.page)), Some((target_uid, target_page)));
    assert_eq!(pending.target.as_ref().map(|target| target.name.as_str()), Some(target_name.as_str()));

    u.frame(vec![]);
    u.app.session.active = 1;
    assert_eq!(u.app.session.ds().unwrap().uid, other_uid, "the UI switched tabs while the card was displayed");
    assert_eq!(u.app.ui.pending_opens.len(), 1, "the switch happens before dispatch");
    u.frame(vec![]);

    assert_eq!(u.app.session.ds().unwrap().uid, other_uid, "the user's active tab stays in front");
    let layers = |uid: u64| {
        let doc = &u.app.session.docs.iter().find(|doc| doc.uid == uid).unwrap().doc;
        doc.node(doc.pages[0]).unwrap().children.len()
    };
    assert_eq!((layers(target_uid), layers(other_uid)), (1, 0), "the drop lands in the tab that received it");
}

#[test]
fn dropping_a_document_on_canvas_opens_it_as_a_new_file() {
    let dir = Temp::new();
    let path = dir.path("Dropped.figcraft");
    let mut saved = Session::new();
    saved.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let mut u = Ui::new(Session::new());
    u.app.ui.home = false;
    u.frame(vec![]);
    let before = u.app.session.doc().unwrap().clone();
    let s = drop_file(&mut u, &path);
    assert!(has_text(&s, "Drop to open"), "dragging a document over the canvas says it opens");
    let s = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&s, "Opening as a new file"), "the card says so too");
    u.frame(vec![]);
    assert!(u.app.ui.pending_opens.is_empty());
    assert_eq!(u.app.session.docs.len(), 2, "a tab of its own");
    assert_eq!(u.app.session.ds().unwrap().path.as_deref(), Some(path.to_string_lossy().as_ref()), "in front");
    assert_eq!(u.app.session.docs[0].doc.as_ref(), &before, "the file that was open gets no pages added");
}

#[test]
fn a_document_dropped_on_canvas_without_a_file_on_disk_opens_as_a_new_file() {
    // Every drop in the browser (#916).
    let dir = Temp::new();
    let saved = dir.path("Saved.figcraft");
    Session::new().execute("file.saveAs", &json!({"path": saved.to_string_lossy()})).unwrap();
    let bytes = std::fs::read(&saved).unwrap();
    let mut u = Ui::new(Session::new());
    u.app.ui.home = false;
    u.frame(vec![]);
    let pos = u.app.canvas.rect.center();
    let file: egui::DroppedFileHandle = std::sync::Arc::new(DroppedBytes("Shared.figcraft".into(), bytes));
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files: vec![file], ..Default::default() });
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    assert_eq!(u.app.ui.last_error, None);
    assert_eq!(u.app.session.docs.len(), 2, "a tab of its own");
    assert_eq!(u.app.session.docs[0].doc.pages.len(), 1, "no pages added to the open file");
    assert_eq!(u.app.session.docs[1].path, None, "with no save path made up for it");
}

/// Lets go of `files` at `at`, from the canvas's corner: they wait to open. The point on the page.
fn let_go(u: &mut Ui, files: &[std::path::PathBuf], at: egui::Vec2) -> figcraft_geom::Point {
    let pos = u.app.canvas.rect.min + at;
    let dropped_files = files.iter().map(|p| std::sync::Arc::new(Dropped(p.clone())) as egui::DroppedFileHandle).collect();
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files, ..Default::default() });
    u.app.to_page(pos)
}

/// The boxes of the layers on the page shown, once the files waiting are open.
fn boxes_once_open(u: &mut Ui) -> Vec<figcraft_geom::Rect> {
    for _ in 0..4 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    let doc = u.app.session.doc().unwrap();
    doc.node(u.app.session.page().unwrap()).unwrap().children.iter().map(|c| doc.world_bounds(*c).unwrap()).collect()
}

fn square_svg(dir: &Temp, name: &str, side: u32) -> std::path::PathBuf {
    let path = dir.path(name);
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"><rect width="{side}" height="{side}"/></svg>"#);
    std::fs::write(&path, svg).unwrap();
    path
}

/// Drops `files` together at `at`, from the canvas's corner. The point on the page, and the boxes of the
/// layers they add.
fn dropped_together(
    session: Session,
    zoom: f64,
    files: &[std::path::PathBuf],
    at: egui::Vec2,
) -> (Ui, figcraft_geom::Point, Vec<figcraft_geom::Rect>) {
    let mut u = Ui::new(session);
    u.app.ui.home = false;
    u.frame(vec![]);
    u.app.session.ds_mut().unwrap().view.zoom = zoom;
    let at = let_go(&mut u, files, at);
    let boxes = boxes_once_open(&mut u);
    (u, at, boxes)
}

#[test]
fn files_of_a_second_drop_before_the_first_open_have_their_own_place() {
    let dir = Temp::new();
    let [a, b, c] = ["a.svg", "b.svg", "c.svg"].map(|n| square_svg(&dir, n, 40));
    // The second drop may be at the point of the first.
    for next in [egui::vec2(400.0, 300.0), egui::vec2(200.0, 150.0)] {
        let mut u = Ui::new(Session::new());
        u.app.ui.home = false;
        u.frame(vec![]);
        let first = let_go(&mut u, std::slice::from_ref(&a), egui::vec2(200.0, 150.0));
        let second = let_go(&mut u, &[b.clone(), c.clone()], next);
        let boxes = boxes_once_open(&mut u);
        assert!(boxes[0].center().distance(first) < 1.0 && boxes[1].center().distance(second) < 1.0, "{boxes:?}");
        assert!(boxes[2].x0 > boxes[1].x1, "beside the one dropped with it: {boxes:?}");
    }
}

#[test]
fn a_drop_right_after_another_at_the_same_point_starts_there_too() {
    let dir = Temp::new();
    let [a, b] = ["a.svg", "b.svg"].map(|n| square_svg(&dir, n, 40));
    let mut u = Ui::new(Session::new());
    u.app.ui.home = false;
    u.frame(vec![]);
    let_go(&mut u, &[a], egui::vec2(300.0, 200.0));
    while !u.app.ui.pending_opens.is_empty() {
        u.frame(vec![]);
    }
    let at = let_go(&mut u, &[b], egui::vec2(300.0, 200.0));
    let boxes = boxes_once_open(&mut u);
    assert!(boxes.len() == 2 && boxes.iter().all(|b| b.center().distance(at) < 1.0), "{boxes:?}");
}

#[test]
fn files_waiting_for_an_answer_stay_beside_those_already_open() {
    let dir = Temp::new();
    let bad = dir.path("bad.png");
    std::fs::write(&bad, "not an image").unwrap();
    let files = [square_svg(&dir, "a.svg", 40), bad, square_svg(&dir, "b.svg", 40)];
    let mut u = Ui::new(Session::new());
    u.app.ui.home = false;
    u.frame(vec![]);
    let_go(&mut u, &files, egui::vec2(300.0, 200.0));
    // A file that opens in between asks whether to try again with higher limits.
    u.app.ui.pending_opens.insert(
        1,
        crate::pending_open::PendingOpen {
            label: "big.fig".into(),
            params: json!({"path": dir.path("big.fig").to_string_lossy()}),
            command: "file.open",
            target: None,
            read: None,
            opened: Some(Box::new(|app, _| {
                let dropped = json!({"path": "big.fig", "x": 0, "y": 0});
                assert!(crate::import_report::offer_retry(app, "file.import", dropped, false));
            })),
        },
    );
    for _ in 0..4 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.pending_opens.len(), 2, "the rest waits");
    // The answer is yes.
    let retry = u.app.ui.fig_import_retries.pop_front().unwrap();
    u.app.ui.pending_opens.insert(0, retry.pending);
    let boxes = boxes_once_open(&mut u);
    assert_eq!(boxes.len(), 2);
    assert!(boxes[1].x0 > boxes[0].x1, "{boxes:?}");
}

/// What the user can do between the drop and the import, in a board with two pages and another tab.
#[derive(Clone, Copy, Debug)]
enum Meanwhile {
    Zoom(f64),
    Pan,
    Resize,
    HideToolbar,
    OtherPage(f64),
    OtherTab,
}

#[test]
fn files_come_in_by_the_view_they_were_dropped_in() {
    use Meanwhile::{HideToolbar, OtherPage, OtherTab, Pan, Resize, Zoom};
    let dir = Temp::new();
    let svg = |name: &str, (w, h): (u32, u32)| {
        let path = dir.path(name);
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect width="{w}" height="{h}"/></svg>"#);
        std::fs::write(&path, svg).unwrap();
        path
    };
    let (wide, large, small) = (svg("wide.svg", (2400, 600)), svg("large.svg", (6000, 4000)), svg("small.svg", (90, 50)));
    let table = dir.path("table.csv");
    std::fs::write(&table, "a,b\n1,2").unwrap();
    // In the middle of the canvas, near its left edge and above the bottom toolbar.
    let (middle, left, bottom) = (egui::vec2(0.5, 0.5), egui::vec2(0.06, 0.4), egui::vec2(0.5, 0.85));
    let drops = [
        (vec![wide.clone()], middle),
        (vec![large.clone()], bottom),
        (vec![small.clone()], left),
        (vec![large.clone(), wide, small], left),
        (vec![large, table], bottom),
    ];

    // The boxes on the page of the drop.
    let imported = |files: &[std::path::PathBuf], scaled: bool, at: egui::Vec2, meanwhile: &[Meanwhile]| {
        let mut session = Session::new();
        session.execute("file.newBoard", &json!({})).unwrap();
        session.execute("pref.importAssetsAtZoom", &json!({"on": scaled})).unwrap();
        let (board, first) = (session.active, session.page().unwrap());
        let second = session.execute("page.add", &json!({"name": "Second"})).unwrap()["id"].clone();
        session.execute("page.select", &json!({"id": first})).unwrap();
        let mut u = Ui::new(session);
        u.app.ui.home = false;
        u.frame(vec![]);
        let at = at * u.app.canvas.rect.size();
        let_go(&mut u, files, at);
        for change in meanwhile {
            let s = &mut u.app.session;
            match change {
                Zoom(zoom) => s.ds_mut().unwrap().view.zoom = *zoom,
                Pan => {
                    let view = &mut s.ds_mut().unwrap().view;
                    (view.cx, view.cy) = (view.cx + 300.0, view.cy - 200.0);
                }
                Resize => u.screen = egui::vec2(900.0, 600.0),
                HideToolbar => s.ds_mut().unwrap().view.ui_hidden = true,
                OtherPage(zoom) => {
                    s.execute("page.select", &json!({"id": second})).unwrap();
                    s.ds_mut().unwrap().view.zoom = *zoom;
                }
                OtherTab => {
                    s.execute("file.new", &json!({})).unwrap();
                }
            }
        }
        u.frame(vec![]);
        assert!(!u.app.ui.pending_opens.is_empty(), "the change comes before the import");
        let shown = |u: &Ui| {
            let view = &u.app.session.docs[board].view;
            (u.app.session.active, u.app.session.docs[board].page, view.cx, view.cy, view.zoom)
        };
        let before = shown(&u);
        for _ in 0..4 {
            u.frame(vec![]);
        }
        assert!(u.app.ui.pending_opens.is_empty());
        assert_eq!(shown(&u), before, "{meanwhile:?}: the user's view stays");
        let doc = &u.app.session.docs[board].doc;
        doc.node(first).unwrap().children.iter().map(|c| doc.world_bounds(*c).unwrap()).collect::<Vec<_>>()
    };
    let changes: [&[Meanwhile]; 9] = [
        &[Zoom(0.5)],
        &[Zoom(3.0)],
        &[Pan],
        &[Resize],
        &[HideToolbar],
        &[OtherPage(0.5)],
        &[OtherPage(3.0), Pan],
        &[OtherTab],
        &[Resize, OtherPage(0.25), Pan, HideToolbar, OtherTab],
    ];
    for (files, at) in &drops {
        for scaled in [true, false] {
            let still = imported(files, scaled, *at, &[]);
            assert_eq!(still.len(), files.len());
            for change in changes {
                assert_eq!(imported(files, scaled, *at, change), still, "{files:?}, scaled: {scaled}, at {at:?}, {change:?}");
            }
        }
    }
}

#[test]
fn a_table_dropped_with_images_starts_at_the_pointer() {
    let dir = Temp::new();
    let path = |name: &str| dir.path(name);
    for name in ["a.svg", "b.svg"] {
        std::fs::write(path(name), r#"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60"><rect width="80" height="60"/></svg>"#).unwrap();
    }
    std::fs::write(path("one.csv"), "a,b\n1,2").unwrap();
    std::fs::write(path("two.CSV"), "c,d\n3,4").unwrap();
    for order in [["a.svg", "one.csv", "b.svg", "two.CSV"], ["one.csv", "two.CSV", "a.svg", "b.svg"]] {
        let mut session = Session::new();
        session.execute("file.newBoard", &json!({})).unwrap();
        let (_u, at, boxes) = dropped_together(session, 1.0, &order.map(path), egui::vec2(300.0, 200.0));
        assert_eq!(boxes.len(), 4, "{order:?}");
        let of = |name: &str| boxes[order.iter().position(|n| *n == name).unwrap()];
        assert_eq!(of("one.csv").origin(), at, "{order:?}: the table starts at the pointer");
        assert!(of("a.svg").center().distance(at) < 1.0, "{order:?}: the first image is centred there");
        for (first, next) in [("a.svg", "b.svg"), ("one.csv", "two.CSV")] {
            assert!(of(next).x0 > of(first).x1 && of(next).y0 == of(first).y0, "{order:?}: {next} beside {first}: {boxes:?}");
        }
    }
}

#[test]
fn large_images_dropped_together_near_the_edge_get_the_same_size() {
    let dir = Temp::new();
    let files = ["a.svg", "b.svg"].map(|n| dir.path(n));
    for file in &files {
        std::fs::write(file, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4800" height="3200"><rect width="4800" height="3200"/></svg>"#)
            .unwrap();
    }
    let drop_at = |at| {
        let mut session = Session::new();
        session.execute("pref.importAssetsAtZoom", &json!({"on": true})).unwrap();
        let (u, _, boxes) = dropped_together(session, 0.5, &files, at);
        assert!((boxes[1].width() - boxes[0].width()).abs() < 1e-6, "at {at:?}: {boxes:?}");
        (u, boxes)
    };
    let (u, boxes) = drop_at(egui::vec2(90.0, 200.0));
    let left = u.app.to_page(u.app.canvas.rect.min).x;
    assert!(boxes[0].x0 > left - 2.0, "the first shows whole: {boxes:?}, the canvas starts at {left}");
    // Let go over the left panel, out of the view.
    drop_at(egui::vec2(-90.0, 700.0));
}

#[test]
fn dropping_several_files_on_canvas_places_them_side_by_side() {
    let dir = Temp::new();
    let paths: Vec<_> = ["a.svg", "b.svg", "c.svg"].iter().map(|n| dir.path(n)).collect();
    // The artwork starts at another place in each file.
    for (path, (w, h)) in paths.iter().zip([(200, 100), (300, 40), (60, 260)]) {
        let (x, y) = (w / 4, h / 5);
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"><rect x="{x}" y="{y}" width="{x}" height="{y}" fill="#f00"/></svg>"##
        );
        std::fs::write(path, svg).unwrap();
    }
    for (scaled, as_group) in [(false, false), (false, true), (true, false), (true, true)] {
        for zoom in [0.25, 1.0, 64.0] {
            let case = format!("at {zoom}, scaled: {scaled}, as groups: {as_group}");
            let mut session = Session::new();
            session.execute("pref.importAssetsAtZoom", &json!({"on": scaled})).unwrap();
            session.execute("pref.importAssetsAsGroups", &json!({"on": as_group})).unwrap();
            let (u, at, rects) = dropped_together(session, zoom, &paths, egui::vec2(300.0, 200.0));
            assert!(u.app.ui.pending_opens.is_empty(), "{case}");
            assert_eq!(rects.len(), 3, "{case}");
            for pair in rects.windows(2) {
                let gap = pair[1].x0 - pair[0].x1;
                assert!(gap > 0.0, "{case}: left to right with a gap: {rects:?}");
                assert!(!scaled || gap * zoom < 100.0, "{case}: next to each other on the screen: {rects:?}");
                assert!((pair[1].y0 - pair[0].y0).abs() < 1e-6, "{case}: from the same top: {rects:?}");
            }
            assert_eq!(u.app.session.ds().unwrap().view.zoom, zoom, "{case}");
            assert!(rects[0].center().distance(at) * zoom < 1.0, "{case}: the first under the pointer, {at:?}: {rects:?}");
        }
    }
}

#[test]
fn canvas_import_uses_queued_page_and_restores_the_page_selected_while_waiting() {
    let dir = Temp::new();
    let path = dir.path("Queued.svg");
    std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#f00"/></svg>"##)
        .unwrap();

    let mut session = Session::new();
    let target_uid = session.ds().unwrap().uid;
    let first_page = session.page().unwrap();
    session.execute("page.add", &json!({"name": "Second page"})).unwrap();
    let second_page = session.page().unwrap();
    let second_page_shape = session.execute("node.create", &json!({"type": "rectangle", "x": 30, "y": 40, "width": 12, "height": 14})).unwrap()["id"]
        .as_u64()
        .map(figcraft_doc::NodeId)
        .unwrap();
    session.execute("page.select", &json!({"id": first_page})).unwrap();
    session.execute("file.new", &json!({"name": "Other tab"})).unwrap();
    let other_uid = session.ds().unwrap().uid;
    session.active = 0;
    let mut u = Ui::new(session);
    u.app.ui.home = false;
    u.frame(vec![]);
    let pos = u.app.canvas.rect.center();
    let file: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path));
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files: vec![file], ..Default::default() });
    let queued_params = u.app.ui.pending_opens[0].params.clone();
    assert_eq!(u.app.ui.pending_opens[0].target.as_ref().map(|target| (target.uid, target.page)), Some((target_uid, first_page)));

    u.frame(vec![]);
    u.app.session.execute("page.select", &json!({"id": second_page})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": [second_page_shape]})).unwrap();
    u.app.session.active = 1;
    u.frame(vec![]);
    let target_index = u.app.session.docs.iter().position(|doc| doc.uid == target_uid).unwrap();
    let imported = u.app.session.docs[target_index].doc.node(first_page).unwrap().children[0];
    let doc = &u.app.session.docs[target_index].doc;
    assert_eq!(doc.page_of(imported), Some(first_page));
    let bounds = doc.world_bounds(imported).unwrap();
    assert!((bounds.center().x - queued_params["x"].as_f64().unwrap()).abs() < 1.0);
    assert!((bounds.center().y - queued_params["y"].as_f64().unwrap()).abs() < 1.0);
    assert_eq!(doc.node(second_page).unwrap().children, [second_page_shape]);
    assert_eq!(u.app.session.ds().unwrap().uid, other_uid);
    assert_eq!(u.app.session.docs[target_index].page, second_page, "the page selected during the wait is restored");
    assert_eq!(u.app.session.docs[target_index].selection, [second_page_shape], "the restored page keeps its selection");

    u.app.session.active = target_index;
    u.app.session.execute("edit.delete", &json!({})).unwrap();
    let doc = &u.app.session.docs[target_index].doc;
    assert!(doc.node(second_page).unwrap().children.is_empty(), "the next edit acts on the restored page selection");
    assert_eq!(doc.node(first_page).unwrap().children.len(), 1, "the imported object on the queued page remains");
}

#[test]
fn queued_canvas_import_is_cancelled_if_its_page_is_deleted() {
    let dir = Temp::new();
    let path = dir.path("Removed target.svg");
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#).unwrap();

    let mut session = Session::new();
    let target_uid = session.ds().unwrap().uid;
    session.execute("page.add", &json!({"name": "Keep this page"})).unwrap();
    let target_page = session.page().unwrap();
    session.execute("file.new", &json!({"name": "Other tab"})).unwrap();
    let other_uid = session.ds().unwrap().uid;
    session.active = 0;
    let mut u = Ui::new(session);
    u.app.ui.home = false;
    u.frame(vec![]);
    let pos = u.app.canvas.rect.center();
    let file: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path));
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files: vec![file], ..Default::default() });
    u.app.session.execute("page.delete", &json!({"id": target_page})).unwrap();
    let other_before = u.app.session.docs.iter().find(|doc| doc.uid == other_uid).unwrap().doc.clone();
    u.app.ui.pending_open_frames = 2;
    crate::pending_open::pending_opens(&mut u.app, &u.ctx);
    assert_eq!(u.app.session.docs.iter().find(|doc| doc.uid == other_uid).unwrap().doc, other_before);
    let target = u.app.session.docs.iter().find(|doc| doc.uid == target_uid).unwrap();
    assert_eq!(target.doc.pages.len(), 1);
    assert!(!target.doc.nodes().any(|node| node.name == "Removed target"));
    assert!(u.app.ui.last_error.as_deref().is_some_and(|error| error.contains("destination page was removed")));
}

#[test]
fn queued_canvas_import_is_cancelled_if_its_document_is_closed() {
    let dir = Temp::new();
    let path = dir.path("Closed target.svg");
    std::fs::write(&path, r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#).unwrap();

    let mut session = Session::new();
    let target_uid = session.ds().unwrap().uid;
    session.execute("file.new", &json!({"name": "Other tab"})).unwrap();
    let other_uid = session.ds().unwrap().uid;
    session.active = 0;
    let mut u = Ui::new(session);
    u.app.ui.home = false;
    u.frame(vec![]);
    let pos = u.app.canvas.rect.center();
    let file: egui::DroppedFileHandle = std::sync::Arc::new(Dropped(path));
    u.frame_raw(egui::RawInput { events: vec![Event::PointerMoved(pos)], dropped_files: vec![file], ..Default::default() });
    u.frame(vec![]);
    let other_before = u.app.session.docs.iter().find(|doc| doc.uid == other_uid).unwrap().doc.clone();
    let target_index = u.app.session.docs.iter().position(|doc| doc.uid == target_uid).unwrap();
    u.app.session.docs.remove(target_index);
    u.app.session.active = 0;

    while !u.app.ui.pending_opens.is_empty() {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.docs.len(), 1);
    assert_eq!(u.app.session.ds().unwrap().uid, other_uid);
    assert_eq!(u.app.session.doc().unwrap(), other_before.as_ref());
    assert!(u.app.ui.last_error.as_deref().is_some_and(|error| error.contains("destination document was closed")));
}

#[test]
fn dropping_an_unsupported_file_on_the_home_screen_opens_nothing() {
    let dir = Temp::new();
    let path = dir.path("unsupported.txt");
    std::fs::write(&path, "not a design").unwrap();
    let mut u = first_run();
    u.app.ui.home = true;
    drop_file(&mut u, &path);
    assert!(u.app.session.docs.is_empty());
    assert!(u.app.ui.home);
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Drop a .figcraft, .fig, .jam, .sketch, .json, .svg or image file."));
}

#[test]
fn sketch_files_open_and_drop_as_documents() {
    let p = std::path::Path::new("/tmp/Design.SKETCH");
    assert!(crate::opens(p));
    assert!(crate::is_document(p));
}

#[test]
fn a_jam_file_is_a_document_open_and_drops_take() {
    // FigJam `.jam` files (#1342) open like `.fig` files, from File ▸ Open, a drop or the
    // command line, and a drop on the canvas opens one as a file of its own.
    for name in ["Board.jam", "BOARD.JAM"] {
        let path = std::path::Path::new(name);
        assert!(crate::open::opens(path) && crate::open::is_document(path), "{name}");
    }
}

/// The Preferences dialog can be opened and toggled from the home screen via
/// the `Cmd/Ctrl + ,` shortcut as well as by clicking Preferences in the sidebar.
#[test]
fn home_screen_preferences_shortcut_and_sidebar_access() {
    let _keys = crate::shortcuts_tests::user_keys();
    let mut u = first_run();
    u.app.ui.home = true;
    u.frame(vec![]);
    assert!(!u.app.ui.preferences);

    // Ctrl/Cmd + Comma opens Preferences on the Home screen.
    u.frame(vec![
        Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND },
        Event::Key { key: Key::Comma, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::COMMAND },
    ]);
    assert!(u.app.ui.preferences, "Ctrl/Cmd+, should open Preferences from the Home screen");

    // Escape closes Preferences.
    press(&mut u, Key::Escape);
    assert!(!u.app.ui.preferences, "Escape should close Preferences");

    // Clicking Preferences in the sidebar opens Preferences.
    let s = shapes(&mut u);
    click(&mut u, text_center(&s, "Preferences"));
    assert!(u.app.ui.preferences, "Clicking Preferences in sidebar should open Preferences");

    // Clicking it again toggles it closed.
    let s = shapes(&mut u);
    click(&mut u, text_center(&s, "Preferences"));
    assert!(!u.app.ui.preferences, "Clicking Preferences in sidebar again should close it");
}

/// Closing the only tab shows the home screen; Shift+Cmd/Ctrl+T there opens its file again, in
/// front of the home screen.
#[test]
fn the_reopen_closed_tab_shortcut_works_on_the_home_screen() {
    let _keys = crate::shortcuts_tests::user_keys();
    let dir = std::env::temp_dir().join(format!("figcraft-home-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("only.figcraft").to_string_lossy().into_owned();
    let mut u = Ui::new(Session::new());
    u.app.run("file.save", json!({"path": path})).unwrap();
    u.app.run("file.close", json!({})).unwrap();
    u.frame(vec![]);
    assert!(u.app.session.docs.is_empty(), "the home screen, nothing open");

    let t = |pressed| Event::Key { key: Key::T, physical_key: None, pressed, repeat: false, modifiers: Modifiers::SHIFT | Modifiers::COMMAND };
    u.frame(vec![t(true), t(false)]);
    u.frame(vec![]);
    let reopened: Vec<_> = u.app.session.docs.iter().map(|d| d.path.clone()).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(reopened, vec![Some(path)]);
    assert!(!u.app.ui.home, "the reopened file is in front");
}

/// Puts the default keys of these commands back when the test ends, a failing one too.
struct DefaultKeys<'a>(&'a mut Ui, &'static [&'static str]);

impl Drop for DefaultKeys<'_> {
    fn drop(&mut self) {
        for id in self.1 {
            self.0.app.run("pref.shortcut", json!({"id": id, "reset": true}));
        }
    }
}

/// Cmd/Ctrl+, given to Reopen closed tab (taken from Preferences) reopens the closed file on the
/// home screen too, instead of opening Preferences.
#[test]
fn a_key_taken_from_preferences_runs_its_new_command_on_the_home_screen() {
    let _keys = crate::shortcuts_tests::user_keys();
    let dir = std::env::temp_dir().join(format!("figcraft-home-reopen-comma-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("only.figcraft").to_string_lossy().into_owned();
    let mut u = Ui::new(Session::new());
    let u = DefaultKeys(&mut u, &["file.reopenClosed", "app.preferences"]);
    u.0.app.run("pref.shortcut", json!({"id": "file.reopenClosed", "keys": ["Shift+Cmd+T", "Cmd+,"], "replace": true})).unwrap();
    u.0.app.run("file.save", json!({"path": path})).unwrap();
    u.0.app.run("file.close", json!({})).unwrap();
    u.0.frame(vec![]);
    assert!(u.0.app.session.docs.is_empty(), "the home screen, nothing open");

    let comma = |pressed| Event::Key { key: Key::Comma, physical_key: None, pressed, repeat: false, modifiers: Modifiers::COMMAND };
    u.0.frame(vec![comma(true), comma(false)]);
    u.0.frame(vec![]);
    let reopened: Vec<_> = u.0.app.session.docs.iter().map(|d| d.path.clone()).collect();
    let preferences = u.0.app.ui.preferences;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(reopened, vec![Some(path)], "the key's new command ran");
    assert!(!preferences, "Preferences no longer has the key");
}

/// One press is one step back through the closed tabs, also when egui reruns the frame: with the
/// last closed file gone, the press only reports it and the file closed before stays closed.
#[test]
fn a_discarded_pass_does_not_reopen_a_second_tab_on_the_home_screen() {
    let _keys = crate::shortcuts_tests::user_keys();
    let dir = std::env::temp_dir().join(format!("figcraft-home-reopen-discard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = dir.join("first.figcraft").to_string_lossy().into_owned();
    let gone = dir.join("gone.figcraft").to_string_lossy().into_owned();
    let mut u = Ui::new(Session::new());
    u.app.run("file.save", json!({"path": first})).unwrap();
    u.app.run("file.new", json!({})).unwrap();
    u.app.run("file.save", json!({"path": gone})).unwrap();
    // First, then the one that will be gone: that is the last closed.
    u.app.run("file.close", json!({"index": 0})).unwrap();
    u.app.run("file.close", json!({"index": 0})).unwrap();
    std::fs::remove_file(&gone).unwrap();
    u.frame(vec![]);
    assert!(u.app.session.docs.is_empty(), "the home screen, nothing open");

    let t = |pressed| Event::Key { key: Key::T, physical_key: None, pressed, repeat: false, modifiers: Modifiers::SHIFT | Modifiers::COMMAND };
    u.frame_raw_with_discard(egui::RawInput { events: vec![t(true), t(false)], ..Default::default() });
    u.frame(vec![]);
    let opened = u.app.session.docs.len();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(opened, 0, "the missing file is reported; the one closed before it waits for the next press");
}

#[test]
fn home_tabs_and_template_cards_signal_a_click_even_without_accesskit() {
    use egui::CursorIcon;
    let mut u = first_run();
    let hover = |u: &mut Ui, p| u.frame_output(vec![Event::PointerMoved(p)]).platform_output.cursor_icon;
    let home = shapes(&mut u);
    for name in ["Templates", "Preferences"] {
        assert_eq!(hover(&mut u, text_center(&home, name)), CursorIcon::PointingHand, "{name}");
    }
    u.ctx.enable_accesskit();
    let cards = templates_tab(&mut u);
    assert_eq!(hover(&mut u, text_center(&cards, "Dashboard")), CursorIcon::PointingHand);
    let search = text_center(&cards, "Search templates");
    assert_eq!(hover(&mut u, search), CursorIcon::Text);
    let card = text_center(&cards, "Dashboard");
    u.frame(vec![
        Event::PointerMoved(card),
        Event::PointerButton { pos: card, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
    ]);
    assert_ne!(hover(&mut u, search), CursorIcon::PointingHand, "the pressed card no longer contains the pointer");
    u.frame(vec![Event::PointerButton { pos: search, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
}
