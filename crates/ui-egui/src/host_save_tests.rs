//! In a page host the browser hands files to the host: a Save of the document the host opened goes
//! out under the host's file name, a Save As under the document's own name. A host that confirms
//! what it stores leaves the document unsaved until it answers.

use std::sync::{Arc, Mutex};

use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services};

type Saved = Arc<Mutex<Vec<String>>>;

/// The tab (document uid) the host's file opened as.
type Owner = std::rc::Rc<std::cell::Cell<Option<u64>>>;

/// The file in front is the one the host opened (as its bridge records once the file is in front).
fn host_opened(app: &FigApp, owner: &Owner) {
    owner.set(Some(app.session.ds().unwrap().uid));
}

/// Services that save by downloads, with a document file the host opened.
struct Host {
    got: Saved,
    file: Option<&'static str>,
    owner: Owner,
}

impl Services for Host {
    fn downloads(&self) -> bool {
        true
    }
    fn download(&mut self, name: &str, _bytes: &[u8]) -> bool {
        self.got.lock().unwrap().push(name.to_string());
        true
    }
    fn host_file(&self, doc: u64) -> Option<String> {
        self.file.filter(|_| self.owner.get() == Some(doc)).map(str::to_string)
    }
}

fn app(file: Option<&'static str>) -> (FigApp, Saved) {
    let got = Saved::default();
    let owner = Owner::default();
    let mut app = FigApp::new(Session::empty(), Box::new(Host { got: got.clone(), file, owner: owner.clone() }));
    app.session.execute("file.new", &json!({"name": "Original"})).unwrap();
    host_opened(&app, &owner);
    (app, got)
}

#[test]
fn save_keeps_the_name_the_host_opened() {
    let (mut app, got) = app(Some("client.figcraft"));
    app.save();
    assert_eq!(got.lock().unwrap().as_slice(), ["client.figcraft"]);
}

#[test]
fn save_as_uses_the_document_s_own_name() {
    let (mut app, got) = app(Some("client.figcraft"));
    app.save_as_dialog();
    assert_eq!(got.lock().unwrap().as_slice(), ["Original.figcraft"]);
}

#[test]
fn without_a_host_file_or_for_a_copy_format_save_is_a_save_as() {
    for file in [None, Some("design.json"), Some("export.fig")] {
        let (mut app, got) = app(file);
        app.save();
        assert_eq!(got.lock().unwrap().as_slice(), ["Original.figcraft"], "{file:?}");
    }
}

/// A host that answers later whether it stored a document file ([`crate::Delivery::Pending`]):
/// the files it was handed wait here; exports still arrive as plain downloads.
#[derive(Default)]
struct Confirming {
    documents: Documents,
    downloads: Saved,
    owner: Owner,
}

impl Services for Confirming {
    fn downloads(&self) -> bool {
        true
    }
    fn download(&mut self, name: &str, _bytes: &[u8]) -> bool {
        self.downloads.lock().unwrap().push(name.to_string());
        true
    }
    fn deliver_document(&mut self, name: &str, _bytes: &[u8], file: figcraft_engine::cmd::file::FileSnapshot, save_as: bool) -> crate::Delivery {
        self.documents.borrow_mut().push((name.to_string(), file, save_as));
        crate::Delivery::Pending
    }
    fn host_file(&self, doc: u64) -> Option<String> {
        (self.owner.get() == Some(doc)).then(|| "client.figcraft".into())
    }
}

type Documents = std::rc::Rc<std::cell::RefCell<Vec<(String, figcraft_engine::cmd::file::FileSnapshot, bool)>>>;

fn confirming() -> (FigApp, Documents, Saved) {
    let host = Confirming::default();
    let (documents, downloads, owner) = (host.documents.clone(), host.downloads.clone(), host.owner.clone());
    let mut app = FigApp::new(Session::empty(), Box::new(host));
    app.session.execute("file.new", &json!({"name": "Original"})).unwrap();
    host_opened(&app, &owner);
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    (app, documents, downloads)
}

fn toast(app: &FigApp) -> String {
    app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default()
}

#[test]
fn save_as_command_requests_a_new_file_even_when_the_name_matches() {
    let (mut app, documents, _) = confirming();
    app.session.doc_mut().unwrap().name = "client".into();
    for (command, save_as) in [("file.saveAs", true), ("file.save", false)] {
        crate::menus::invoke(&mut app, command);
        let (name, file, requested) = documents.borrow_mut().pop().unwrap();
        assert_eq!(name, "client.figcraft");
        assert_eq!(requested, save_as);
        app.document_stored(&name, file);
    }
}

#[test]
fn a_save_the_host_has_not_confirmed_keeps_the_unsaved_changes() {
    let (mut app, documents, downloads) = confirming();
    app.save_as_dialog();
    assert_eq!(documents.borrow().len(), 1, "the document file went to the host");
    assert!(downloads.lock().unwrap().is_empty(), "not as a plain download");
    assert!(app.session.ds().unwrap().is_dirty(), "nothing is saved until the host says so");
    assert!(!toast(&app).starts_with("Saved"), "the user isn't told it is saved yet: {}", toast(&app));
    let (name, file, _) = documents.borrow_mut().remove(0);
    app.document_stored(&name, file);
    assert!(!app.session.ds().unwrap().is_dirty());
    assert_eq!(toast(&app), "Saved Original.figcraft");
}

#[test]
fn edits_made_before_the_host_confirms_stay_unsaved() {
    let (mut app, documents, _) = confirming();
    app.save_as_dialog();
    app.session.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    let (name, file, _) = documents.borrow_mut().remove(0);
    app.document_stored(&name, file);
    assert!(app.session.ds().unwrap().is_dirty(), "the second rectangle never reached the host");
}

#[test]
fn a_save_the_host_did_not_store_stays_unsaved_and_says_why() {
    let (mut app, documents, _) = confirming();
    app.save_as_dialog();
    let (name, _file, _) = documents.borrow_mut().remove(0);
    app.document_not_stored(&name, "you can only view this file");
    assert!(app.session.ds().unwrap().is_dirty());
    let error = app.ui.last_error.clone().unwrap_or_default();
    assert!(error.contains("Original.figcraft") && error.contains("you can only view this file"), "{error}");
}

#[test]
fn exports_are_never_document_saves() {
    let (mut app, documents, downloads) = confirming();
    let id = app.session.ds().unwrap().selection[0];
    crate::export_panel::save_one(&mut app, &[id], &figcraft_doc::ExportSetting::default(), "Rectangle.png");
    assert!(documents.borrow().is_empty());
    assert_eq!(downloads.lock().unwrap().as_slice(), ["Rectangle.png"]);
    assert!(app.session.ds().unwrap().is_dirty(), "an export saves nothing");
}

/// #1025: a host-confirmed save of a file whose font record may be incomplete says so too.
#[test]
fn a_host_confirmed_save_says_when_its_font_record_may_be_incomplete() {
    let (mut app, documents, _) = confirming();
    let s = &mut app.session;
    let text = s.execute("text.create", &json!({"text": "Hamburgefonstiv", "x": 0, "y": 0})).unwrap()["id"].clone();
    let text = figcraft_engine::params::id_of(&text).unwrap();
    // Two collections of 65 modes: more combinations than a save checks.
    let modes: Vec<String> = (0..65).map(|i| format!("M{i}")).collect();
    for (collection, var, key) in [("Families", "Family", "fontFamily"), ("Styles", "Style", "fontStyle")] {
        s.execute("variable.createCollection", &json!({"name": collection, "modes": modes})).unwrap();
        s.execute("variable.create", &json!({"collection": collection, "name": var, "type": "string", "value": "Regular"})).unwrap();
        let id = s.doc().unwrap().variables.get(var).unwrap().id.clone();
        s.doc_mut().unwrap().get_mut(text).unwrap().bound.insert(key.into(), id);
    }
    app.save_as_dialog();
    let (name, file, _) = documents.borrow_mut().remove(0);
    app.document_stored(&name, file);
    assert!(toast(&app).starts_with("Saved Original.figcraft. Some fonts may be missing"), "{}", toast(&app));
}

/// `file.save` with no `path` sent over the control channel, as a page host's script sends it.
fn control_save(app: &mut FigApp, params: serde_json::Value) -> Result<serde_json::Value, String> {
    crate::control::handle(app, &egui::Context::default(), "engine.execute", &json!({"command": "file.save", "params": params}))
}

/// #3195: a programmatic Save of the document the host opened hands it to the host as the user's
/// Save does, instead of asking for a path no browser has.
#[test]
fn a_programmatic_save_hands_the_host_opened_document_to_the_host() {
    let (mut app, got) = app(Some("client.figcraft"));
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let r = control_save(&mut app, json!({})).unwrap();
    assert_eq!(got.lock().unwrap().as_slice(), ["client.figcraft"]);
    assert_eq!(r["name"], "client.figcraft");
    assert_eq!(r["saved"], true);
    assert!(r.get("data").is_none(), "the file's bytes went to the host, not back to the caller");
    assert!(!app.session.ds().unwrap().is_dirty());
}

#[test]
fn a_programmatic_save_the_host_must_confirm_is_pending() {
    let (mut app, documents, downloads) = confirming();
    let r = control_save(&mut app, json!({})).unwrap();
    assert_eq!((r["saved"].clone(), r["pending"].clone()), (json!(false), json!(true)));
    assert_eq!(documents.borrow().len(), 1);
    assert_eq!(documents.borrow()[0].0, "client.figcraft");
    assert!(downloads.lock().unwrap().is_empty());
    assert!(app.session.ds().unwrap().is_dirty(), "nothing is saved until the host says so");
    let (name, file, _) = documents.borrow_mut().remove(0);
    app.document_stored(&name, file);
    assert!(!app.session.ds().unwrap().is_dirty());
}

/// A host that takes no file.
struct Refusing(Owner);

impl Services for Refusing {
    fn downloads(&self) -> bool {
        true
    }
    fn host_file(&self, doc: u64) -> Option<String> {
        (self.0.get() == Some(doc)).then(|| "client.figcraft".into())
    }
}

#[test]
fn a_programmatic_save_the_host_did_not_take_says_so() {
    let owner = Owner::default();
    let mut app = FigApp::new(Session::empty(), Box::new(Refusing(owner.clone())));
    app.session.execute("file.new", &json!({"name": "Original"})).unwrap();
    host_opened(&app, &owner);
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let error = control_save(&mut app, json!({})).unwrap_err();
    assert!(error.contains("client.figcraft") && error.contains("wasn't saved"), "{error}");
    assert!(app.session.ds().unwrap().is_dirty());
}

#[test]
fn without_a_host_file_a_programmatic_save_still_needs_a_path() {
    for file in [None, Some("export.fig")] {
        let (mut app, got) = app(file);
        let error = control_save(&mut app, json!({})).unwrap_err();
        assert!(error.contains("no path yet"), "{file:?}: {error}");
        assert!(got.lock().unwrap().is_empty(), "{file:?}");
    }
}

#[test]
fn a_programmatic_save_of_another_tab_is_not_the_host_file() {
    let (mut app, got) = app(Some("client.figcraft"));
    let first = app.session.ds().unwrap().uid;
    app.session.execute("file.new", &json!({"name": "Second"})).unwrap();
    let r = crate::control::handle(
        &mut app,
        &egui::Context::default(),
        "engine.execute",
        &json!({"command": "file.save", "params": {}, "document": first}),
    );
    assert!(r.is_err(), "{r:?}");
    assert!(got.lock().unwrap().is_empty());
}

/// Another document in front (a new file, or one opened since) is never handed over under the
/// host's file name, so it can't replace the host's file: neither by a programmatic Save nor by
/// the user's.
#[test]
fn a_save_of_another_document_in_front_never_replaces_the_host_file() {
    let (mut app, got) = app(Some("client.figcraft"));
    app.session.execute("file.new", &json!({"name": "Second"})).unwrap();
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let error = control_save(&mut app, json!({})).unwrap_err();
    assert!(error.contains("no path yet"), "{error}");
    assert!(got.lock().unwrap().is_empty(), "nothing went to the host");
    app.save();
    assert_eq!(got.lock().unwrap().as_slice(), ["Second.figcraft"], "the user's Save is a Save As under its own name");
    // Back on the host's document, a Save is of the host's file again.
    app.session.active = 0;
    control_save(&mut app, json!({})).unwrap();
    assert_eq!(got.lock().unwrap().last().map(String::as_str), Some("client.figcraft"));
}

/// A queued file (as a page host queues the file it sends) learns the tab its own open made, and
/// only that: a file dropped behind it in the same queue, or a host file that fails to open, never
/// hands its tab to another.
#[test]
fn a_queued_open_learns_the_tab_it_made_and_no_other() {
    type Learned = std::rc::Rc<std::cell::RefCell<Vec<(&'static str, Option<u64>)>>>;
    fn svg(width: u32) -> Vec<u8> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="20"><rect width="{width}" height="20"/></svg>"#).into_bytes()
    }
    fn queue(u: &mut crate::layers_drag_tests::Ui, name: &str, bytes: Vec<u8>, learned: Option<(&'static str, &Learned)>) {
        let opened = learned.map(|(tag, learned)| {
            let learned = learned.clone();
            Box::new(move |_: &mut FigApp, doc: Option<u64>| learned.borrow_mut().push((tag, doc))) as crate::pending_open::Opened
        });
        u.app.ui.pending_opens.push(crate::pending_open::PendingOpen {
            label: name.into(),
            params: json!({"name": name}),
            command: "file.open",
            target: None,
            read: Some(Box::pin(std::future::ready(Ok(bytes)))),
            opened,
        });
    }
    let learned = Learned::default();
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let before: Vec<u64> = u.app.session.docs.iter().map(|d| d.uid).collect();
    queue(&mut u, "Host.svg", svg(40), Some(("host", &learned)));
    queue(&mut u, "Dropped.svg", svg(80), None);
    queue(&mut u, "Broken.figcraft", b"not a document".to_vec(), Some(("broken", &learned)));
    for _ in 0..6 {
        u.frame(vec![]);
    }
    assert!(u.app.ui.pending_opens.is_empty());
    let made: Vec<u64> = u.app.session.docs.iter().map(|d| d.uid).filter(|uid| !before.contains(uid)).collect();
    assert_eq!(made.len(), 2, "the two SVGs opened");
    assert_eq!(learned.borrow().as_slice(), [("host", Some(made[0])), ("broken", None)]);
    let host = u.app.session.docs.iter().find(|d| d.uid == made[0]).unwrap();
    assert!(host.doc.nodes().any(|n| matches!(n.kind, figcraft_doc::NodeKind::Rectangle) && (n.width - 40.0).abs() < 0.5), "the host's own file");
}

/// Parameters `file.save` doesn't take are refused as the engine refuses them, before anything
/// is handed to the host.
#[test]
fn a_programmatic_save_with_unknown_parameters_is_refused() {
    let (mut app, got) = app(Some("client.figcraft"));
    app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    for params in [json!({"pth": "a.figcraft"}), json!({"overwrite": true, "force": true})] {
        let error = control_save(&mut app, params.clone()).unwrap_err();
        assert!(error.contains("unknown parameter"), "{params}: {error}");
    }
    assert!(got.lock().unwrap().is_empty(), "nothing went to the host");
    assert!(app.session.ds().unwrap().is_dirty());
}
