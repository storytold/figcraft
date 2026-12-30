//! The home screen's project library, drawn headless: the sidebar's sections and Favorites, a
//! folder's page, New folder, Delete folder (its files are kept), the context menu's favourites
//! and Move to folder, dragging a file onto a folder, grid and list keeping the folder and the
//! filters, boards found before their pictures are read, empty pages, the search, a missing file,
//! a save that fails, a library another window changed, a quit that can't keep the library, and
//! inspection confined to the automation roots.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Event, Modifiers, PointerButton, Pos2, Shape};
use figcraft_engine::Session;
use figcraft_engine::projects::{Favorite, Projects};
use serde_json::Value;

use crate::home_projects::KindFilter;
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center, texts};
use crate::{ProjectsNotSaved, Services};

#[derive(Default)]
struct Log {
    saved: Vec<Projects>,
    /// Saving fails while this is set.
    fail: bool,
    /// Another window saved this library: a save that doesn't overwrite it is refused.
    theirs: Option<Projects>,
    revealed: usize,
}

struct Watch(Arc<Mutex<Log>>);
impl Services for Watch {
    fn save_projects(&mut self, projects: &Projects, overwrite: bool) -> Result<(), ProjectsNotSaved> {
        let mut log = self.0.lock().unwrap();
        if log.fail {
            return Err(ProjectsNotSaved::Failed("disk full".into()));
        }
        if log.theirs.is_some() && !overwrite {
            return Err(ProjectsNotSaved::Changed);
        }
        log.theirs = None;
        log.saved.push(projects.clone());
        Ok(())
    }
    fn reload_projects(&mut self) -> Result<Projects, String> {
        self.0.lock().unwrap().theirs.take().ok_or_else(|| "nothing saved".into())
    }
    fn reveal_path(&mut self, _: &std::path::Path) {
        self.0.lock().unwrap().revealed += 1;
    }
}

/// A library on disk: `brand.figcraft` in NORTHWIND BUILDERS (a favourite), `post.figcraft` in no
/// folder, an empty Social Media folder, and `missing.figcraft`, which isn't there.
struct Lib {
    u: Ui,
    log: Arc<Mutex<Log>>,
    northwind: String,
    social: String,
    brand: String,
    post: String,
    gone: String,
    dir: PathBuf,
}

fn lib(tag: &str) -> Lib {
    let dir = std::env::temp_dir().join(format!("figcraft-home-projects-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, figcraft_format::save_bytes(&figcraft_doc::Document::new("File"), None).unwrap()).unwrap();
        path.to_string_lossy().into_owned()
    };
    let (brand, post) = (write("brand.figcraft"), write("post.figcraft"));
    let gone = dir.join("missing.figcraft").to_string_lossy().into_owned();
    let mut s = Session::empty();
    s.prefs.getting_started_dismissed = true;
    // As the desktop app has it: kept between runs.
    s.projects.kept = true;
    let northwind = s.projects.create_folder("NORTHWIND BUILDERS", 1).unwrap();
    let social = s.projects.create_folder("Social Media", 2).unwrap();
    s.projects.move_files(&[brand.clone(), gone.clone()], Some(&northwind), 3).unwrap();
    s.projects.touch(&post, None, 4);
    s.projects.set_favorite(&Favorite::Folder(northwind.clone()), true, 5).unwrap();
    s.projects.unsaved = false;
    let mut u = Ui::new(s);
    u.app.ui.home = true;
    let log = Arc::new(Mutex::new(Log::default()));
    u.app.services = Box::new(Watch(log.clone()));
    settle(&mut u);
    Lib { u, log, northwind, social, brand, post, gone, dir }
}

impl Drop for Lib {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn projects(u: &Ui) -> Value {
    u.app.inspect()["homeProjects"].clone()
}

/// Frames until the files' dates and pictures are in (read on a thread of their own).
fn settle(u: &mut Ui) -> Vec<Shape> {
    for _ in 0..60 {
        u.frame(vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
    shapes(u)
}

fn shapes(u: &mut Ui) -> Vec<Shape> {
    flat(&u.frame_output(vec![]).shapes)
}

fn click_with(u: &mut Ui, p: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }]);
    }
    u.frame(vec![]);
}

fn click(u: &mut Ui, p: Pos2) {
    click_with(u, p, PointerButton::Primary);
}

/// The middle of the last text `s` drawn (a dialog's button over its title, a menu over the page).
fn last_center(s: &[Shape], text: &str) -> Pos2 {
    let (_, p, size) = texts(s).into_iter().rev().find(|(t, _, _)| t == text).unwrap_or_else(|| panic!("no text {text:?}"));
    p + size / 2.0
}

/// Click the sidebar row called `text` (the sidebar is the left 240 points).
fn sidebar(u: &mut Ui, text: &str) -> Vec<Shape> {
    let s = shapes(u);
    let (_, p, size) = texts(&s).into_iter().find(|(t, p, _)| t == text && p.x < 240.0).unwrap_or_else(|| panic!("no {text:?} in the sidebar"));
    click(u, p + size / 2.0);
    settle(u)
}

fn type_text(u: &mut Ui, text: &str) {
    u.frame(vec![Event::Text(text.into())]);
    u.frame(vec![]);
}

#[test]
fn the_sidebar_has_the_library_and_its_favourites_open_a_folder() {
    let mut l = lib("sidebar");
    let s = shapes(&mut l.u);
    for item in ["Recents", "All projects", "All folders", "Favorites", "NORTHWIND BUILDERS"] {
        assert!(has_text(&s, item), "{item}");
    }
    assert_eq!(projects(&l.u)["favorites"], serde_json::json!(["NORTHWIND BUILDERS"]));
    let s = sidebar(&mut l.u, "NORTHWIND BUILDERS");
    assert_eq!(l.u.app.inspect()["homeSection"], "folder");
    assert_eq!(projects(&l.u)["folder"], l.northwind.as_str());
    // Its files (one of them missing) and the way back to every folder.
    for item in ["All folders", "brand", "missing", "File not found"] {
        assert!(has_text(&s, item), "{item}: {:?}", texts(&s).iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    assert_eq!(projects(&l.u)["files"], serde_json::json!(["brand", "missing"]));
    // Folding Favorites away (its heading: the last "Favorites" in the sidebar) hides its rows.
    let s = shapes(&mut l.u);
    let (_, p, size) = texts(&s).into_iter().rfind(|(t, p, _)| t == "Favorites" && p.x < 240.0).unwrap();
    click(&mut l.u, p + size / 2.0);
    assert_eq!(projects(&l.u)["favoritesOpen"], false);
    let s = shapes(&mut l.u);
    assert!(!texts(&s).iter().any(|(t, p, _)| t == "NORTHWIND BUILDERS" && p.x < 240.0));
}

#[test]
fn a_new_folder_is_named_in_its_dialog_and_kept() {
    let mut l = lib("new");
    let s = sidebar(&mut l.u, "All folders");
    assert!(has_text(&s, "NORTHWIND BUILDERS"));
    click(&mut l.u, text_center(&s, "New folder"));
    assert_eq!(projects(&l.u)["dialog"]["kind"], "newFolder");
    type_text(&mut l.u, "LUMEN");
    let s = shapes(&mut l.u);
    click(&mut l.u, last_center(&s, "Create"));
    let lib = &l.u.app.session.projects;
    let lumen = lib.folders.iter().find(|f| f.name == "LUMEN").expect("made").id.clone();
    assert_eq!(projects(&l.u)["folder"], lumen.as_str(), "its page shows");
    settle(&mut l.u);
    assert!(l.log.lock().unwrap().saved.last().is_some_and(|p| p.folder(&lumen).is_some()), "kept at once");
    // Empty, it says so.
    let s = shapes(&mut l.u);
    assert!(has_text(&s, "This folder is empty"));
}

#[test]
fn renaming_a_folder_refuses_a_name_another_folder_has() {
    let mut l = lib("rename");
    crate::home_projects::open_folder(&mut l.u.app, &l.social.clone());
    let _ = l.u.app.session.projects.create_folder("Apresentações", 9);
    l.u.app.ui.home_view.projects.dialog = Some(crate::home_projects::Dialog::Rename { id: l.social.clone(), name: "apresentações".into() });
    let s = settle(&mut l.u);
    assert!(has_text(&s, "Another folder has this name."));
    click(&mut l.u, last_center(&s, "Rename"));
    assert_eq!(l.u.app.session.projects.folder(&l.social).unwrap().name, "Social Media", "refused");
    l.u.app.ui.home_view.projects.dialog = Some(crate::home_projects::Dialog::Rename { id: l.social.clone(), name: "Social".into() });
    let s = settle(&mut l.u);
    click(&mut l.u, last_center(&s, "Rename"));
    assert_eq!(l.u.app.session.projects.folder(&l.social).unwrap().name, "Social");
}

#[test]
fn deleting_a_folder_asks_and_keeps_its_files() {
    let mut l = lib("delete");
    let s = sidebar(&mut l.u, "All folders");
    click_with(&mut l.u, text_center(&s, "NORTHWIND BUILDERS"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    click(&mut l.u, text_center(&s, "Delete folder…"));
    let s = settle(&mut l.u);
    for line in ["Delete the folder NORTHWIND BUILDERS?", "Its 2 files stay in All projects, in no folder.", "No file is deleted from your disk."] {
        assert!(has_text(&s, line), "{line}: {:?}", texts(&s).iter().map(|t| &t.0).collect::<Vec<_>>());
    }
    click(&mut l.u, last_center(&s, "Delete folder"));
    let p = &l.u.app.session.projects;
    assert!(p.folder(&l.northwind).is_none());
    assert!(p.folder(&l.social).is_some(), "another folder stays");
    assert_eq!(p.files.len(), 3, "every file is still in the library");
    assert!(p.files.iter().all(|f| f.folder.is_none()));
    assert!(std::path::Path::new(&l.brand).exists(), "and on disk");
    assert!(p.favorites.is_empty());
}

#[test]
fn the_file_menu_adds_to_favorites_and_moves_to_a_folder() {
    let mut l = lib("menu");
    let s = sidebar(&mut l.u, "All projects");
    click_with(&mut l.u, text_center(&s, "post"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    for item in ["Open", "Add to favorites", "Move to folder", "Remove from projects…"] {
        assert!(has_text(&s, item), "{item}");
    }
    click(&mut l.u, text_center(&s, "Add to favorites"));
    assert!(l.u.app.session.projects.is_favorite(&Favorite::File(l.post.clone())));
    let s = settle(&mut l.u);
    assert!(texts(&s).iter().any(|(t, p, _)| t == "post" && p.x < 240.0), "in the sidebar");
    // Move to folder ▸ NORTHWIND BUILDERS.
    click_with(&mut l.u, last_center(&s, "post"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    let row = text_center(&s, "Move to folder");
    for _ in 0..30 {
        l.u.frame(vec![Event::PointerMoved(row)]);
    }
    let s = shapes(&mut l.u);
    click(&mut l.u, text_center(&s, "    NORTHWIND BUILDERS"));
    assert_eq!(l.u.app.session.projects.file(&l.post).unwrap().folder.as_deref(), Some(l.northwind.as_str()));
    // And out again.
    let s = settle(&mut l.u);
    click_with(&mut l.u, last_center(&s, "post"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    click(&mut l.u, text_center(&s, "Remove from folder"));
    assert_eq!(l.u.app.session.projects.file(&l.post).unwrap().folder, None);
    assert!(std::path::Path::new(&l.post).exists());
}

/// The colour the last text `text` drawn was painted in.
fn text_color(s: &[Shape], text: &str) -> egui::Color32 {
    s.iter()
        .rev()
        .find_map(|s| {
            matches!(s, Shape::Text(t) if t.galley.text() == text).then(|| match s {
                Shape::Text(t) => t.fallback_color,
                _ => egui::Color32::TRANSPARENT,
            })
        })
        .unwrap_or_else(|| panic!("no text {text:?}"))
}

fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let c = |x: egui::Color32| figcraft_color::Color::new(f32::from(x.r()) / 255.0, f32::from(x.g()) / 255.0, f32::from(x.b()) / 255.0, 1.0);
    c(a).contrast(c(b))
}

/// Open `post`'s menu and hover Move to folder until its submenu shows; the menu as drawn before
/// the hover, and after.
fn open_move_to_folder(l: &mut Lib) -> (Vec<Shape>, Vec<Shape>) {
    let s = sidebar(&mut l.u, "All projects");
    click_with(&mut l.u, text_center(&s, "post"), PointerButton::Secondary);
    // Past the popup's fade-in, so the colours are the ones it settles on.
    for _ in 0..30 {
        l.u.frame(vec![]);
    }
    let menu = shapes(&mut l.u);
    let row = text_center(&menu, "Move to folder");
    for _ in 0..30 {
        l.u.frame(vec![Event::PointerMoved(row)]);
    }
    (menu, shapes(&mut l.u))
}

#[test]
fn move_to_folder_reads_on_the_file_menu_in_both_themes() {
    // The file menu is the theme's popup; its Move to folder row and submenu used the menu bar's
    // dark colours, white on white in the light theme and dark on dark in its submenu.
    for dark in [false, true] {
        let mut l = lib(if dark { "move-dark" } else { "move-light" });
        l.u.app.session.execute(if dark { "view.themeDark" } else { "view.themeLight" }, &serde_json::json!({})).unwrap();
        let (menu, open) = open_move_to_folder(&mut l);
        let panel = crate::theme::Tokens::get(&l.u.ctx).panel;
        for (s, label) in [(&menu, "Move to folder"), (&open, "    NORTHWIND BUILDERS"), (&open, "New folder…")] {
            let ratio = contrast(text_color(s, label), panel);
            assert!(ratio >= 4.5, "{label} at {ratio:.2}:1 on the popup (dark {dark})");
        }
    }
}

#[test]
fn the_file_menu_reopens_with_move_to_folder_closed() {
    let mut l = lib("move-reopen");
    let (_, open) = open_move_to_folder(&mut l);
    assert!(has_text(&open, "    NORTHWIND BUILDERS"), "the submenu opened");
    // A click elsewhere closes the menu; opened again, its submenu stays shut until hovered.
    let s = sidebar(&mut l.u, "All projects");
    assert!(!has_text(&s, "    NORTHWIND BUILDERS"), "the menu closed");
    click_with(&mut l.u, text_center(&s, "post"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    assert!(has_text(&s, "Move to folder"), "the menu opened again");
    assert!(!has_text(&s, "    NORTHWIND BUILDERS"), "Move to folder reopened by itself");
}

#[test]
fn a_file_dragged_onto_a_folder_goes_in_it() {
    let mut l = lib("drag");
    // Social Media in the sidebar's Favorites, to drop on.
    l.u.app.session.projects.set_favorite(&Favorite::Folder(l.social.clone()), true, 6).unwrap();
    crate::home_projects::open_folder(&mut l.u.app, &l.northwind.clone());
    let s = settle(&mut l.u);
    let (from, to) = (text_center(&s, "brand"), text_center(&s, "Social Media"));
    l.u.drag_to(from, to);
    l.u.button(to, false);
    settle(&mut l.u);
    assert_eq!(l.u.app.session.projects.file(&l.brand).unwrap().folder.as_deref(), Some(l.social.as_str()));
}

#[test]
fn grid_and_list_keep_the_folder_and_the_filters() {
    let mut l = lib("views");
    crate::home_projects::open_folder(&mut l.u.app, &l.northwind.clone());
    l.u.app.ui.home_view.projects.kind = KindFilter::Design;
    l.u.app.ui.home_view.projects.filter = "bra".into();
    let s = settle(&mut l.u);
    assert_eq!(projects(&l.u)["view"], "grid");
    assert!(has_text(&s, "brand") && !has_text(&s, "missing"), "filtered");
    // The list button, at the right end of the toolbar row.
    let y = text_center(&s, "1 file").y;
    click(&mut l.u, Pos2::new(1400.0 - 14.0, y));
    let s = settle(&mut l.u);
    let v = projects(&l.u);
    assert_eq!(
        (v["view"].as_str(), v["folder"].as_str(), v["kind"].as_str(), v["filter"].as_str()),
        (Some("list"), Some(l.northwind.as_str()), Some("design"), Some("bra"))
    );
    for header in ["Name", "Type", "Folder", "Last modified"] {
        assert!(has_text(&s, header), "{header}");
    }
    assert!(has_text(&s, "brand") && !has_text(&s, "missing"));
    assert_eq!(l.u.app.session.prefs.home_views.get("projects").map(String::as_str), Some("list"), "kept in the preferences");
    assert_eq!(l.u.app.session.prefs.home_views.get("recents"), None, "the recent files keep their own");
    // Nothing matching: said so, with a way back.
    l.u.app.ui.home_view.projects.filter = "zzz".into();
    let s = settle(&mut l.u);
    assert!(has_text(&s, "Nothing here matches"));
    click(&mut l.u, text_center(&s, "Clear filters"));
    assert_eq!(l.u.app.ui.home_view.projects.kind, KindFilter::All);
    assert!(l.u.app.ui.home_view.projects.filter.is_empty());
}

#[test]
fn the_search_finds_folders_and_library_files() {
    let mut l = lib("search");
    l.u.app.ui.home_view.file_query = "social".into();
    let s = settle(&mut l.u);
    assert!(has_text(&s, "Folders") && has_text(&s, "Social Media"));
    click(&mut l.u, text_center(&s, "Social Media"));
    assert_eq!(projects(&l.u)["folder"], l.social.as_str());
    assert!(l.u.app.ui.home_view.file_query.is_empty());
    // A file found by its folder's name.
    l.u.app.ui.home_view.file_query = "northwind".into();
    let s = settle(&mut l.u);
    assert!(has_text(&s, "Projects") && has_text(&s, "brand"));
}

#[test]
fn a_missing_file_offers_to_be_located_and_is_never_dropped() {
    let mut l = lib("missing");
    crate::home_projects::open_folder(&mut l.u.app, &l.northwind.clone());
    let s = settle(&mut l.u);
    click_with(&mut l.u, text_center(&s, "missing"), PointerButton::Secondary);
    let s = shapes(&mut l.u);
    assert!(has_text(&s, "Locate file…"));
    for _ in 0..30 {
        l.u.frame(vec![]);
    }
    assert!(l.u.app.session.projects.file(&l.gone).is_some(), "still known");
}

/// Preview images in the main content area (right of the sidebar).
fn images(s: &[Shape]) -> usize {
    s.iter()
        .filter(|s| matches!(s, Shape::Mesh(m) if m.texture_id != egui::TextureId::default() && m.vertices.iter().any(|v| v.pos.x > 240.0)))
        .count()
}

/// Give the file at `path` a picture, saved after the one Home last read.
fn give_picture(u: &mut Ui, path: &str) {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(64, 32, image::Rgba([200, 40, 40, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    std::fs::write(path, figcraft_format::save_bytes(&figcraft_doc::Document::new("File"), Some(&png)).unwrap()).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
    u.advance_clock(10.0);
}

#[test]
fn a_folder_card_shows_the_pictures_of_its_files() {
    let mut l = lib("previews");
    let s = sidebar(&mut l.u, "All folders");
    assert_eq!(images(&s), 0, "brand has no picture yet");
    // brand gets a picture: NORTHWIND BUILDERS' card shows it; the empty Social Media shows none.
    give_picture(&mut l.u, &l.brand);
    let s = settle(&mut l.u);
    assert_eq!(images(&s), 1, "the folder's file's picture is on its card");
    // In the list there are no cards to show it on.
    l.u.app.session.prefs.home_views.insert("projects".into(), "list".into());
    let s = settle(&mut l.u);
    assert_eq!(images(&s), 0);
}

/// A folder card's pictures run from its start edge: mirrored, the first file's is on the right.
#[test]
fn a_folder_cards_pictures_run_from_its_start_edge() {
    let mut l = lib("previews-mirror");
    l.u.app.session.projects.move_files(std::slice::from_ref(&l.post), Some(&l.northwind), 6).unwrap();
    sidebar(&mut l.u, "All folders");
    let (brand, post) = (l.brand.clone(), l.post.clone());
    give_picture(&mut l.u, &brand);
    give_picture(&mut l.u, &post);
    // The pictures' textures on the page (off the sidebar), read from the left.
    let order = |s: &[Shape], mirrored: bool| {
        let page = |x: f32| if mirrored { x < crate::mirror_tests::WINDOW_W - 240.0 } else { x > 240.0 };
        let mut at: Vec<(f32, egui::TextureId)> = s
            .iter()
            .filter_map(|s| match s {
                Shape::Mesh(m) if m.texture_id != egui::TextureId::default() && m.vertices.iter().all(|v| page(v.pos.x)) => {
                    Some((m.vertices[0].pos.x, m.texture_id))
                }
                _ => None,
            })
            .collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        at.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };
    let english = order(&settle(&mut l.u), false);
    assert_eq!(english.len(), 2, "both pictures are on the card");
    assert_ne!(english[0], english[1]);
    l.u.app.ui.mirrored = true;
    let mut mirrored = order(&settle(&mut l.u), true);
    mirrored.reverse();
    assert_eq!(mirrored, english, "the same pictures, from the other edge");
}

fn press(u: &mut Ui, key: egui::Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
    }
}

/// Move the keyboard down the open menu to the item whose name is `name`.
fn key_to(u: &mut Ui, name: &str) {
    for _ in 0..12 {
        if crate::a11y::focused_name(&u.ctx) == name {
            return;
        }
        press(u, egui::Key::ArrowDown, Modifiers::NONE);
        u.frame(vec![]);
    }
    panic!("no {name:?} in the menu (at {:?})", crate::a11y::focused_name(&u.ctx));
}

/// Open NORTHWIND BUILDERS' Color submenu from the keyboard alone, and pick `color`.
fn color_by_keys(l: &mut Lib, color: &str) {
    let card = egui::Id::unique(("home_folder_card", l.northwind.as_str()));
    l.u.ctx.memory_mut(|m| m.request_focus(card));
    settle(&mut l.u);
    pick_color_by_keys(l, color);
}

/// Open the focused folder's Color submenu with Shift+F10, and pick `color`.
fn pick_color_by_keys(l: &mut Lib, color: &str) {
    press(&mut l.u, egui::Key::F10, Modifiers::SHIFT);
    settle(&mut l.u);
    key_to(&mut l.u, "Color");
    press(&mut l.u, egui::Key::ArrowRight, Modifiers::NONE);
    settle(&mut l.u);
    key_to(&mut l.u, color);
    press(&mut l.u, egui::Key::Enter, Modifiers::NONE);
    settle(&mut l.u);
}

#[test]
fn a_folder_colour_is_picked_by_keyboard_kept_and_taken_away() {
    let mut l = lib("color");
    sidebar(&mut l.u, "All folders");
    let ink = |l: &Lib| crate::home_projects::palette(&crate::theme::Tokens::get(&l.u.ctx));
    assert_eq!(ink(&l).map(|c| c.0), figcraft_engine::projects::FOLDER_COLORS, "a tone for every colour the library keeps");
    let purple = ink(&l)[4].2;
    let edged = |s: &[Shape]| s.iter().any(|s| matches!(s, Shape::Rect(r) if r.stroke.color == purple));
    assert!(!edged(&shapes(&mut l.u)));
    color_by_keys(&mut l, "Purple");
    assert_eq!(l.u.app.session.projects.folder(&l.northwind).unwrap().color.as_deref(), Some("purple"));
    // Shown at once: the card is edged in the colour, its name stays, and what it's called says it.
    let s = shapes(&mut l.u);
    assert!(edged(&s), "tinted");
    assert!(has_text(&s, "NORTHWIND BUILDERS"), "the name stays");
    let named = crate::a11y::focused_name(&l.u.ctx);
    assert!(named.starts_with("NORTHWIND BUILDERS") && named.contains("Purple"), "{named:?}");
    // Kept: what was saved reads back with it after a restart.
    let saved = l.log.lock().unwrap().saved.last().cloned().expect("saved");
    let (back, _) = Projects::from_json(&saved.to_json()).unwrap();
    assert_eq!(back.folder(&l.northwind).unwrap().color.as_deref(), Some("purple"));
    // None takes it away.
    color_by_keys(&mut l, "None");
    assert_eq!(l.u.app.session.projects.folder(&l.northwind).unwrap().color, None);
    assert!(!crate::a11y::focused_name(&l.u.ctx).contains("Purple"));
    assert!(!edged(&shapes(&mut l.u)));
}

/// A folder far down the page, in the grid and in the list: Tab reaches it, brings it into view,
/// and Shift+F10 opens its menu to pick a colour and take it away.
#[test]
fn a_folder_below_the_page_is_reached_by_tab_and_coloured() {
    for (view, kind) in [("grid", "home_folder_card"), ("list", "home_folder_row")] {
        let mut l = lib(&format!("tab-{view}"));
        // The oldest after the library's own two: last in the default newest-first order.
        let last = l.u.app.session.projects.create_folder("ZZ LAST", 3).unwrap();
        for i in 0..40 {
            l.u.app.session.projects.create_folder(&format!("Folder {i:02}"), 10 + i).unwrap();
        }
        l.u.app.session.prefs.home_views.insert("projects".into(), view.into());
        let s = sidebar(&mut l.u, "All folders");
        let bottom = l.u.ctx.content_rect().max.y;
        let below = |s: &[Shape]| crate::mirror_tests::text_rects(s, "ZZ LAST").iter().all(|r| r.min.y >= bottom);
        assert!(below(&s), "{view}: the folder starts below the page");
        let target = egui::Id::unique((kind, last.as_str()));
        for _ in 0..200 {
            if l.u.ctx.memory(|m| m.focused()) == Some(target) {
                break;
            }
            press(&mut l.u, egui::Key::Tab, Modifiers::NONE);
        }
        assert_eq!(l.u.ctx.memory(|m| m.focused()), Some(target), "{view}: Tab reaches it");
        let s = settle(&mut l.u);
        assert!(!below(&s), "{view}: brought into view");
        pick_color_by_keys(&mut l, "Purple");
        assert_eq!(l.u.app.session.projects.folder(&last).unwrap().color.as_deref(), Some("purple"), "{view}");
        pick_color_by_keys(&mut l, "None");
        assert_eq!(l.u.app.session.projects.folder(&last).unwrap().color, None, "{view}");
    }
}

/// A folder's colour is its own: picking another app accent leaves a teal folder teal.
#[test]
fn a_teal_folder_stays_teal_under_another_accent() {
    let mut l = lib("teal-accent");
    sidebar(&mut l.u, "All folders");
    l.u.app.session.projects.set_folder_color(&l.northwind, Some("teal")).unwrap();
    let teal = |l: &Lib| crate::home_projects::palette(&crate::theme::Tokens::get(&l.u.ctx))[3].2;
    let edged = |s: &[Shape], c: egui::Color32| s.iter().any(|s| matches!(s, Shape::Rect(r) if r.stroke.color == c));
    let before = teal(&l);
    assert!(edged(&shapes(&mut l.u), before), "tinted teal");
    l.u.app.session.execute("pref.accentColor", &serde_json::json!({"color": "#0D99FF"})).unwrap();
    let s = settle(&mut l.u);
    let accent = crate::theme::Tokens::get(&l.u.ctx).accent;
    assert_ne!(accent, before, "the accent changed");
    assert_eq!(teal(&l), before, "the swatch keeps its tone");
    assert!(edged(&s, before), "the card keeps its teal");
    assert!(!edged(&s, accent), "and doesn't take the accent");
}

#[test]
fn a_coloured_folder_icon_stays_legible_in_every_theme() {
    for t in [crate::theme::Tokens::light(), crate::theme::Tokens::dark()] {
        let on = [t.bg, t.panel, t.field, t.hover];
        for (id, _, tone) in crate::home_projects::palette(&t) {
            let ink = crate::home_projects::legible(tone, t.icon, &on);
            for b in on {
                assert!(contrast(ink, b) >= 3.0, "{id} on {b:?}: {}", contrast(ink, b));
            }
            // A tone that already reads is kept as it is.
            if on.iter().all(|b| contrast(tone, *b) >= 3.0) {
                assert_eq!(ink, tone, "{id}");
            }
        }
    }
}

#[test]
fn a_coloured_empty_folder_glyph_reads_on_its_tinted_card() {
    for t in [crate::theme::Tokens::light(), crate::theme::Tokens::dark()] {
        for (id, _, tone) in crate::home_projects::palette(&t) {
            let (tile, glyph) = crate::home_projects::tile_colors(&t, tone);
            assert_ne!(tile, t.field, "{id}: the card is tinted");
            assert!(contrast(glyph, tile) >= 3.0, "{id} on {tile:?}: {}", contrast(glyph, tile));
        }
    }
}

#[test]
fn a_folder_found_in_search_says_its_colour() {
    let mut l = lib("search-color");
    l.u.app.session.projects.set_folder_color(&l.northwind, Some("green")).unwrap();
    l.u.app.ui.home_view.file_query = "northwind".into();
    settle(&mut l.u);
    let row = egui::Id::unique(("search_folder", l.northwind.as_str()));
    l.u.ctx.memory_mut(|m| m.request_focus(row));
    settle(&mut l.u);
    let named = crate::a11y::focused_name(&l.u.ctx);
    assert!(named.starts_with("NORTHWIND BUILDERS") && named.contains("Green"), "{named:?}");
}

#[test]
fn a_failed_save_is_said_once_and_tried_again() {
    let mut l = lib("failing");
    l.log.lock().unwrap().fail = true;
    l.u.app.run("projects.createFolder", serde_json::json!({"name": "HARBOR CONSTRUCTION"}));
    l.u.frame(vec![]);
    let toast = l.u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(toast.contains("Couldn't save your folders and favorites") && toast.contains("disk full"), "{toast}");
    assert!(l.u.app.session.projects.unsaved, "still to be kept");
    l.u.app.ui.toast = None;
    for _ in 0..10 {
        l.u.frame(vec![]);
    }
    assert!(l.u.app.ui.toast.is_none(), "said once, not every frame");
    l.log.lock().unwrap().fail = false;
    l.u.advance_clock(1000.0);
    l.u.frame(vec![]);
    assert!(!l.u.app.session.projects.unsaved);
    assert!(l.log.lock().unwrap().saved.last().is_some_and(|p| p.folders.iter().any(|f| f.name == "HARBOR CONSTRUCTION")));
    assert!(l.u.app.ui.toast.as_ref().is_some_and(|t| t.0 == "Your folders and favorites are saved again"));
}

#[test]
fn favorites_show_folders_and_files_and_go_away_without_deleting() {
    let mut l = lib("favorites");
    l.u.app.run("projects.favorite", serde_json::json!({"path": l.post.clone(), "on": true}));
    // The Favorites page.
    l.u.app.ui.home_view.section = crate::home::Section::Favorites;
    let s = settle(&mut l.u);
    assert!(has_text(&s, "NORTHWIND BUILDERS") && has_text(&s, "post"));
    l.u.app.run("projects.favorite", serde_json::json!({"folder": l.northwind.clone(), "on": false}));
    let s = settle(&mut l.u);
    assert!(!texts(&s).iter().any(|(t, p, _)| t == "NORTHWIND BUILDERS" && p.x >= 240.0), "off the page");
    assert!(l.u.app.session.projects.folder(&l.northwind).is_some(), "the folder stays");
}

/// A board not drawn yet reads as a design file: picking Boards first still finds it.
#[test]
fn the_boards_filter_finds_boards_whose_pictures_were_never_read() {
    let mut l = lib("boards");
    let mut board = figcraft_doc::Document::new("Board");
    board.kind = figcraft_doc::FileKind::Board;
    let path = l.dir.join("standup.figcraft");
    std::fs::write(&path, figcraft_format::save_bytes(&board, None).unwrap()).unwrap();
    let path = path.to_string_lossy().into_owned();
    l.u.app.session.projects.touch(&path, None, 7);
    // Boards picked before All projects was ever drawn: no card has asked for a picture.
    l.u.app.ui.home_view.projects.kind = KindFilter::Board;
    l.u.app.ui.home_view.section = crate::home::Section::Projects;
    let s = settle(&mut l.u);
    assert!(has_text(&s, "standup"), "{:?}", texts(&s).iter().map(|t| &t.0).collect::<Vec<_>>());
    assert!(!has_text(&s, "brand") && !has_text(&s, "post"), "design files aren't boards");
    // The library remembers, so the next start knows without reading the file.
    assert_eq!(l.u.app.session.projects.file(&path).and_then(|f| f.kind), Some(figcraft_doc::FileKind::Board));
}

#[test]
fn a_library_another_window_changed_is_asked_about_not_written_over() {
    for keep_mine in [false, true] {
        let mut l = lib(if keep_mine { "changed-mine" } else { "changed-theirs" });
        let mut theirs = l.u.app.session.projects.clone();
        theirs.create_folder("STUDIO NINE", 8).unwrap();
        theirs.kept = false;
        l.log.lock().unwrap().theirs = Some(theirs);
        l.u.app.run("projects.createFolder", serde_json::json!({"name": "HARBOR CONSTRUCTION"}));
        let s = settle(&mut l.u);
        assert_eq!(projects(&l.u)["changedElsewhere"], true);
        assert!(l.log.lock().unwrap().saved.is_empty(), "nothing written over theirs");
        click(&mut l.u, last_center(&s, if keep_mine { "Keep this window's" } else { "Use the other window's" }));
        settle(&mut l.u);
        let names: Vec<&str> = l.u.app.session.projects.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names.contains(&"HARBOR CONSTRUCTION"), keep_mine, "{names:?}");
        assert_eq!(names.contains(&"STUDIO NINE"), !keep_mine, "{names:?}");
        assert!(l.u.app.session.projects.kept, "still this app's library");
        assert!(!l.u.app.session.projects.unsaved);
        assert_eq!(projects(&l.u)["changedElsewhere"], false);
        assert_eq!(l.log.lock().unwrap().saved.len(), usize::from(keep_mine));
    }
}

#[test]
fn quitting_asks_when_the_library_cant_be_kept() {
    let mut l = lib("quit");
    l.log.lock().unwrap().fail = true;
    l.u.app.run("projects.createFolder", serde_json::json!({"name": "HARBOR CONSTRUCTION"}));
    let ctx = l.u.ctx.clone();
    crate::windows::request_close(&mut l.u.app, &ctx);
    let s = settle(&mut l.u);
    assert!(!l.u.app.ui.quit, "the app stays open");
    assert!(projects(&l.u)["quitUnsaved"].as_str().is_some_and(|w| w.contains("disk full")));
    // Cancel: still open, nothing lost.
    click(&mut l.u, last_center(&s, "Cancel"));
    settle(&mut l.u);
    assert!(!l.u.app.ui.quit && l.u.app.session.projects.unsaved);
    // Asked again, and quit anyway.
    crate::windows::request_close(&mut l.u.app, &ctx);
    let s = settle(&mut l.u);
    click(&mut l.u, last_center(&s, "Quit anyway"));
    settle(&mut l.u);
    assert!(l.u.app.ui.quit);
}

#[test]
fn inspection_names_no_file_outside_the_automation_roots() {
    let mut l = lib("confined");
    l.u.app.run("projects.favorite", serde_json::json!({"path": l.post.clone(), "on": true}));
    l.u.app.ui.home_view.projects.dialog = Some(crate::home_projects::Dialog::Forget { paths: vec![l.post.clone()] });
    let open = projects(&l.u);
    assert_eq!(open["dialog"]["paths"], serde_json::json!([l.post.clone()]));
    let roots = Some(Arc::new(figcraft_engine::file_access::Roots::none()));
    let v = figcraft_engine::file_access::confined(roots.as_ref(), || projects(&l.u));
    assert_eq!(v["dialog"]["paths"], serde_json::json!([]));
    assert_eq!(v["favorites"], serde_json::json!(["NORTHWIND BUILDERS"]), "the folder, not the file");
    assert_eq!(v["files"], serde_json::json!([]));
}

#[test]
fn a_folder_lit_for_a_drop_shows_with_an_accent_the_colour_of_the_panel() {
    // The light panel's own colour as the accent: the drop cue must still stand out on the folder.
    let mut l = lib("drop_cue");
    l.u.app.session.prefs.theme = "light".into();
    settle(&mut l.u);
    let panel = crate::theme::Tokens::get(&l.u.ctx).panel;
    let hex = format!("#{:02X}{:02X}{:02X}", panel.r(), panel.g(), panel.b());
    l.u.app.session.execute("pref.accentColor", &serde_json::json!({"color": hex})).unwrap();
    // The Favorites page: the Social Media folder's card, and the post file to drag onto it.
    l.u.app.session.projects.set_favorite(&Favorite::Folder(l.social.clone()), true, 6).unwrap();
    l.u.app.session.projects.set_favorite(&Favorite::File(l.post.clone()), true, 7).unwrap();
    l.u.app.ui.home_view.section = crate::home::Section::Favorites;
    let s = settle(&mut l.u);
    assert!(has_text(&s, "Social Media") && has_text(&s, "post"), "{:?}", texts(&s).iter().map(|t| &t.0).collect::<Vec<_>>());
    let (from, to) = (last_center(&s, "post"), last_center(&s, "Social Media"));
    l.u.drag_to(from, to);
    let s = shapes(&mut l.u);
    let t = crate::theme::Tokens::get(&l.u.ctx);
    assert!(!t.dark && t.accent == panel, "the accent is the panel's colour");
    let cues: Vec<egui::Color32> = s
        .iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.stroke.width == 2.0 && r.rect.contains(to) => Some(r.stroke.color),
            _ => None,
        })
        .collect();
    assert!(!cues.is_empty(), "the folder under the dragged file is lit");
    for cue in cues {
        for ground in [t.panel, t.hover, t.field] {
            let ratio = contrast(cue, ground);
            assert!(ratio >= 3.0, "the drop cue {cue:?} on {ground:?} is {ratio:.2}:1");
        }
    }
    l.u.button(to, false);
    settle(&mut l.u);
    assert_eq!(l.u.app.session.projects.file(&l.post).unwrap().folder.as_deref(), Some(l.social.as_str()), "and takes the drop");
}

/// The library with `post` a favourite too, drawn mirrored or not.
fn favorites_lib(mirrored: bool) -> (Lib, Vec<Shape>) {
    let mut l = lib(&format!("favorites-mirror-{mirrored}"));
    l.u.app.session.projects.set_favorite(&Favorite::File(l.post.clone()), true, 6).unwrap();
    l.u.app.ui.mirrored = mirrored;
    let s = settle(&mut l.u);
    (l, s)
}

/// Mirrored, the sidebar's Favorites (its heading, a folder and a file) run from the right, each
/// as far in from the window's right edge as from its left in English, and still open on a click.
#[test]
fn the_sidebar_favorites_mirror() {
    use crate::mirror_tests::{WINDOW_W, text_rects};
    let ((_en, english), (mut l, mirrored)) = (favorites_lib(false), favorites_lib(true));
    // The last one drawn in the sidebar: the heading comes after the page called Favorites.
    let find = |s: &[Shape], text: &str, rtl: bool| {
        text_rects(s, text)
            .into_iter()
            .rfind(|r| if rtl { r.min.x > WINDOW_W - 240.0 } else { r.max.x < 240.0 })
            .unwrap_or_else(|| panic!("no {text:?} in the sidebar"))
    };
    for text in ["Favorites", "NORTHWIND BUILDERS", "post"] {
        let (en, rtl) = (find(&english, text, false), find(&mirrored, text, true));
        assert!((en.min.x - (WINDOW_W - rtl.max.x)).abs() <= 1.0, "{text:?}: {en:?} in English, {rtl:?} mirrored");
        assert_eq!(en.min.y, rtl.min.y, "{text:?}: on the same line");
    }
    click(&mut l.u, find(&mirrored, "NORTHWIND BUILDERS", true).center());
    settle(&mut l.u);
    assert_eq!(projects(&l.u)["folder"], l.northwind.as_str(), "the folder opens");
    let s = shapes(&mut l.u);
    click(&mut l.u, find(&s, "post", true).center());
    assert!(!l.u.app.ui.home, "the file opens");
}

/// The bounds of the accessible control called (or showing) `name`.
fn control_rect(u: &mut Ui, name: &str) -> egui::Rect {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.label() == Some(name) || n.value() == Some(name))
        .and_then(|n| n.bounds())
        .unwrap_or_else(|| panic!("no {name:?} control"));
    egui::Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32))
}

/// All projects' toolbar, start to end: the page's filter, the type menu, the sort menu and the
/// grid and list buttons. Mirrored, they run from the right, each where English has it mirrored
/// across the window, none over another, and the type menu still picks a type.
#[test]
fn the_library_toolbar_mirrors() {
    use crate::mirror_tests::WINDOW_W;
    let names = ["Filter this page", "All types", "Last modified", "Show as grid", "Show as list"];
    let mut placed = Vec::new();
    for mirrored in [false, true] {
        let mut l = lib(&format!("toolbar-mirror-{mirrored}"));
        l.u.app.ui.mirrored = mirrored;
        l.u.app.ui.home_view.section = crate::home::Section::Projects;
        settle(&mut l.u);
        let rects: Vec<egui::Rect> = names.iter().map(|n| control_rect(&mut l.u, n)).collect();
        for (i, a) in rects.iter().enumerate() {
            for (b, name) in rects[i + 1..].iter().zip(&names[i + 1..]) {
                assert!(!a.intersects(b.shrink(0.5)), "mirrored: {mirrored}, {:?} over {name:?}", names[i]);
            }
        }
        for pair in rects.windows(2) {
            assert_eq!(pair[0].center().x > pair[1].center().x, mirrored, "mirrored: {mirrored}, read from the start: {rects:?}");
        }
        click(&mut l.u, rects[1].center());
        let s = shapes(&mut l.u);
        let (_, p, size) = texts(&s).into_iter().rfind(|(t, ..)| t.ends_with("Boards")).expect("the type menu's Boards");
        click(&mut l.u, p + size / 2.0);
        assert_eq!(l.u.app.ui.home_view.projects.kind, KindFilter::Board, "mirrored: {mirrored}, the type menu picks");
        placed.push(rects);
    }
    for ((name, en), rtl) in names.iter().zip(&placed[0]).zip(&placed[1]) {
        assert!((en.min.x - (WINDOW_W - rtl.max.x)).abs() <= 1.0, "{name:?}: {en:?} in English, {rtl:?} mirrored");
    }
}

/// Favorites (a page of folders and files), as a grid and as a list, then the folder's own page:
/// the titles, the buttons, the way back, a folder and a file each sit where English has them
/// mirrored across the window, and the mirrored folder still opens.
#[test]
fn the_library_heading_folders_and_files_mirror() {
    use crate::mirror_tests::{WINDOW_W, text_rects};
    let names = ["Favorites", "NORTHWIND BUILDERS", "post", "Add file…", "All folders", "NORTHWIND BUILDERS", "Actions for NORTHWIND BUILDERS"];
    for view in ["grid", "list"] {
        let mut placed = Vec::new();
        for mirrored in [false, true] {
            let mut l = lib(&format!("page-mirror-{view}-{mirrored}"));
            l.u.app.session.projects.set_favorite(&Favorite::File(l.post.clone()), true, 6).unwrap();
            l.u.app.ui.mirrored = mirrored;
            l.u.app.ui.home_view.section = crate::home::Section::Favorites;
            l.u.app.session.prefs.home_views.insert("projects".into(), view.into());
            // On the page, not in the sidebar (the window's start 240 points).
            let on_page = |s: &[Shape], text: &str| {
                text_rects(s, text)
                    .into_iter()
                    .find(|r| if mirrored { r.max.x < WINDOW_W - 240.0 } else { r.min.x > 240.0 })
                    .unwrap_or_else(|| panic!("{view}, mirrored: {mirrored}: no {text:?} on the page"))
            };
            let s = settle(&mut l.u);
            let mut rects: Vec<egui::Rect> = names[..3].iter().map(|n| on_page(&s, n)).collect();
            rects.push(control_rect(&mut l.u, names[3]));
            click(&mut l.u, rects[1].center());
            let s = settle(&mut l.u);
            assert_eq!(projects(&l.u)["folder"], l.northwind.as_str(), "{view}, mirrored: {mirrored}: the folder opens");
            rects.extend(names[4..6].iter().map(|n| on_page(&s, n)));
            rects.push(control_rect(&mut l.u, names[6]));
            placed.push(rects);
        }
        for ((name, en), rtl) in names.iter().zip(&placed[0]).zip(&placed[1]) {
            assert!((en.min.x - (WINDOW_W - rtl.max.x)).abs() <= 1.0, "{view}, {name:?}: {en:?} in English, {rtl:?} mirrored");
            assert_eq!(en.min.y, rtl.min.y, "{view}, {name:?}: on the same line");
        }
    }
}
