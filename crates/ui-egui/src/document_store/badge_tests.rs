use egui::accesskit::Node;
use egui::{Event, PointerButton, Pos2, pos2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use super::badge::state_ink;
use super::{Announcer, Conflict, ConflictAnswer, SaveState, Trouble, conflict_question, save_state_badge};
use crate::present_tests::Ui;
use crate::theme::{Tokens, ratio};

const STATES: [SaveState; 9] = [
    SaveState::Saved,
    SaveState::Saving,
    SaveState::Failing(Trouble::Other),
    SaveState::Failing(Trouble::StorageFull),
    SaveState::Failing(Trouble::TooLarge),
    SaveState::Failing(Trouble::TooMuchContent),
    SaveState::Failing(Trouble::NewerVersion),
    SaveState::Conflict(Conflict::Changed),
    SaveState::Conflict(Conflict::Removed),
];

#[test]
fn the_save_state_reads_on_the_tab_strip_in_both_themes() {
    for (theme, t) in [("light", Tokens::light()), ("dark", Tokens::dark())] {
        for state in STATES {
            let r = ratio(state_ink(&t, state), t.tab_bar);
            assert!(r >= 4.5, "{state:?} in {theme}: {r}");
        }
    }
}

#[test]
fn a_failure_and_the_recovery_from_it_are_said_once_and_plain_saves_never() {
    let mut a = Announcer::default();
    let full = SaveState::Failing(Trouble::StorageFull);
    for _ in 0..3 {
        assert_eq!(a.next(SaveState::Saving), None);
        assert_eq!(a.next(SaveState::Saved), None);
    }
    let said = a.next(full).expect("a failure is said");
    assert_eq!(a.next(full), None);
    assert_ne!(a.next(SaveState::Conflict(Conflict::Changed)), Some(said));
    assert!(a.next(SaveState::Saved).is_some(), "the recovery is said");
    assert_eq!(a.next(SaveState::Saving), None);
    assert_eq!(a.next(SaveState::Saved), None);
}

/// One frame of `show` with `events`: what it gave and what is on screen.
fn frame<T>(ctx: &egui::Context, events: Vec<Event>, mut show: impl FnMut(&egui::Context) -> T) -> (T, Vec<Node>) {
    let mut given = None;
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| given = Some(show(ui.ctx())));
    out.textures_delta.clear();
    (given.unwrap(), out.platform_output.accesskit_update.unwrap().nodes.into_iter().map(|(_, n)| n).collect())
}

/// What `show` gives when its control `label` is clicked.
fn clicked<T>(label: &str, mut show: impl FnMut(&egui::Context) -> T) -> T {
    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    frame(&ctx, vec![], &mut show);
    let (_, nodes) = frame(&ctx, vec![], &mut show);
    let b = nodes.iter().find(|n| n.label() == Some(label)).and_then(Node::bounds).unwrap_or_else(|| panic!("{label} isn't on screen"));
    let pos = pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&ctx, vec![Event::PointerMoved(pos), button(true)], &mut show);
    frame(&ctx, vec![button(false)], &mut show).0
}

#[test]
fn a_conflict_asks_what_to_do_and_can_be_asked_again() {
    assert_eq!(clicked("Download a copy", |ctx| conflict_question(ctx, Conflict::Changed)), Some(ConflictAnswer::Download));
    assert_eq!(clicked("Load the stored version", |ctx| conflict_question(ctx, Conflict::Changed)), Some(ConflictAnswer::Reload));
    assert!(clicked("Not saved: changed in another tab", |ctx| save_state_badge(ctx, SaveState::Conflict(Conflict::Changed), false)));
}

#[test]
fn a_removed_document_offers_the_copy_and_no_stored_version() {
    let removed = |ctx: &egui::Context| conflict_question(ctx, Conflict::Removed);
    assert_eq!(clicked("Download a copy", removed), Some(ConflictAnswer::Download));
    let ctx = crate::framework::headless_context();
    ctx.enable_accesskit();
    frame(&ctx, vec![], removed);
    let (_, nodes) = frame(&ctx, vec![], removed);
    assert!(nodes.iter().all(|n| n.label() != Some("Load the stored version")), "it would open empty");
}

/// A window with a document its page keeps and another file, which is in front.
fn hosted_and_another() -> Ui {
    let mut u = Ui::new(Session::new());
    u.app.session.docs[0].hosted = true;
    u.run("file.new", json!({"name": "Another"}));
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    u
}

fn labels(u: &mut Ui) -> Vec<String> {
    let update = u.frame_output(vec![]).platform_output.accesskit_update.unwrap();
    update.nodes.iter().filter_map(|(_, n)| n.label().map(str::to_string)).collect()
}

#[test]
fn the_pages_document_has_no_close_button_and_a_middle_click_leaves_it_open() {
    let mut u = hosted_and_another();
    let close_buttons = |u: &mut Ui| labels(u).iter().filter(|l| *l == "Close tab").count();
    assert_eq!(close_buttons(&mut u), 1, "only the other file's tab closes");
    u.app.session.docs[0].hosted = false;
    u.frame(vec![]);
    assert_eq!(close_buttons(&mut u), 2);
    u.app.session.docs[0].hosted = true;
    let at = pos2(100.0, 20.0);
    for pressed in [true, false] {
        u.frame(vec![
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Middle, pressed, modifiers: Default::default() },
        ]);
    }
    assert_eq!(u.app.session.docs.len(), 2);
}

#[test]
fn close_and_rename_are_offered_for_other_files_only() {
    use crate::menus::{PaletteTab, hosted_refuses, invoke, palette_sections};
    let mut u = hosted_and_another();
    let offered = |u: &Ui, key: &str| palette_sections(&u.app, "", PaletteTab::All).iter().any(|(_, rows)| rows.iter().any(|r| r.key == key));
    for id in ["file.close", "file.rename"] {
        assert!(!hosted_refuses(&u.app, id) && offered(&u, &format!("command:{id}")), "{id}");
    }
    u.run("doc.switch", json!({"index": 0}));
    u.run("page.add", json!({}));
    for id in ["file.close", "file.rename"] {
        assert!(hosted_refuses(&u.app, id) && !offered(&u, &format!("command:{id}")), "{id}");
        // By its shortcut: it says why, and nothing opens.
        u.app.ui.toast = None;
        invoke(&mut u.app, id);
        u.frame(vec![]);
        assert!(u.app.ui.toast.is_some(), "{id} was refused without a word");
    }
    assert!(!u.app.ui.rename_file);
    assert_eq!(u.app.session.docs.len(), 2);
}

/// A platform that keeps the document in front by itself, and answers later.
struct Keeping;

impl crate::Services for Keeping {
    fn host_file(&self, _doc: u64) -> Option<String> {
        Some("Poster.figcraft".into())
    }
    fn save_kept(&mut self, _s: &Session, _doc: u64) -> Option<crate::Delivery> {
        Some(crate::Delivery::Pending)
    }
}

#[test]
fn a_save_of_the_pages_document_says_when_its_font_record_may_be_incomplete() {
    let mut app = crate::FigApp::new(Session::new(), Box::new(Keeping));
    let save = |app: &mut crate::FigApp| {
        let saved = app.save_download(Some("Poster.figcraft")).unwrap();
        (saved.get("warnings").is_some(), app.ui.toast.take().unwrap().0)
    };
    let (warned, plain) = save(&mut app);
    assert!(!warned);
    let s = &mut app.session;
    let text = s.execute("text.create", &json!({"text": "A", "x": 0, "y": 0})).unwrap()["id"].clone();
    let text = figcraft_engine::params::id_of(&text).unwrap();
    // Two collections of 65 modes: more combinations than a save checks.
    let modes: Vec<String> = (0..65).map(|i| format!("M{i}")).collect();
    for (collection, var, key) in [("Families", "Family", "fontFamily"), ("Styles", "Style", "fontStyle")] {
        s.execute("variable.createCollection", &json!({"name": collection, "modes": modes})).unwrap();
        s.execute("variable.create", &json!({"collection": collection, "name": var, "type": "string", "value": "Regular"})).unwrap();
        let id = s.doc().unwrap().variables.get(var).unwrap().id.clone();
        s.doc_mut().unwrap().get_mut(text).unwrap().bound.insert(key.into(), id);
    }
    let (warned, toast) = save(&mut app);
    assert!(warned);
    assert_ne!(toast, plain, "the user isn't told");
}
