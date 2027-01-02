//! A page with a document of its own, driven frame by frame in a browser.

use figcraft_engine::doc::NodeId;
use figcraft_engine::{DocState, Session};
use figcraft_ui_egui::document_store::{DocKey, StoreReply};
use figcraft_ui_egui::{ControlRequest, RequestGate};
use serde_json::{Value, json};
use wasm_bindgen_test::wasm_bindgen_test;

use super::*;
use crate::document_store::tests::{load, save, sleep, tab};
use crate::recovery::Slot as _;

struct NoServices;
impl Services for NoServices {}

struct Page {
    ctx: egui::Context,
    shell: WebShell,
    key: DocKey,
}

impl Page {
    fn new(key: &str) -> Self {
        let (ctx, key) = (egui::Context::default(), DocKey::new(key).unwrap());
        figcraft_ui_egui::framework::install_headless(&ctx);
        let document = crate::page_document::PageDocument::open(key.clone(), "Poster".into(), &ctx);
        let fig = FigApp::new(Session::empty(), Box::new(NoServices));
        Self { ctx, shell: WebShell { fig, host: None, document: Some(document), prototype: None, workspace: None, to_refit: Vec::new() }, key }
    }

    /// The page once its document is open.
    async fn opened(key: &str) -> Self {
        let mut page = Self::new(key);
        page.frames_until(|p| p.document().is_open()).await;
        page
    }

    fn document(&self) -> &crate::page_document::PageDocument {
        self.shell.document.as_ref().unwrap()
    }

    fn frame(&mut self) {
        let (shell, mut frame) = (&mut self.shell, eframe::Frame::_new_kittest());
        let mut out = self.ctx.run_ui(egui::RawInput::default(), |ui| {
            eframe::App::logic(shell, ui.ctx(), &mut frame);
            eframe::App::ui(shell, ui, &mut frame);
        });
        out.textures_delta.clear();
    }

    async fn frames_until(&mut self, done: impl Fn(&Self) -> bool) {
        for _ in 0..500 {
            self.frame();
            if done(self) {
                return;
            }
            sleep(10).await;
        }
        panic!("it never came to that");
    }

    /// A frame in whose UI pass the document gets a rectangle.
    fn edit(&mut self) {
        let (reply, _) = std::sync::mpsc::channel();
        let params = json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}});
        let method = "engine.execute".to_string();
        self.shell.fig.control_queue.push(ControlRequest { roots: None, id: json!(1), method, params, reply, state: RequestGate::new() });
        self.frame();
        assert_eq!(layers(self.shell.fig.session.ds().unwrap()), 1);
    }

    /// The recovery copies its storage has.
    fn copies(&self) -> Vec<Value> {
        LocalSlot(self.document().recovery_key()).read().map(|list| serde_json::from_str(&list).unwrap()).unwrap_or_default()
    }
}

fn layers(d: &DocState) -> usize {
    d.doc.get(d.doc.pages[0]).unwrap().children.len()
}

/// Whether the browser would ask before the page goes away.
fn asks_to_leave() -> bool {
    let window = web_sys::window().unwrap();
    let leaving = window.document().unwrap().create_event("BeforeUnloadEvent").unwrap();
    leaving.init_event_with_bubbles_and_cancelable("beforeunload", false, true);
    !window.dispatch_event(&leaving).unwrap()
}

#[wasm_bindgen_test]
async fn closing_the_page_right_after_an_edit_asks_and_saves_it() {
    let mut page = Page::opened("closed at once").await;
    assert!(!asks_to_leave());
    page.edit();
    assert!(asks_to_leave());
    // Asking began the save, which ends without another frame.
    until(|| !asks_to_leave()).await;
    assert_ne!(load(&mut tab(), &page.key).await, Ok(StoreReply::Loaded(None)));
}

/// Wait for `done`, with no frame: the page has none once it stopped.
async fn until(done: impl Fn() -> bool) {
    for _ in 0..500 {
        if done() {
            return;
        }
        sleep(10).await;
    }
    panic!("it never came to that");
}

#[wasm_bindgen_test]
async fn a_document_that_cant_be_opened_can_be_downloaded_with_the_keyboard_at_once() {
    let dom = web_sys::window().unwrap().document().unwrap();
    let line = dom.create_element("div").unwrap();
    line.set_id(LOADING_ID);
    dom.body().unwrap().append_child(&line).unwrap();
    let (mut other, key) = (tab(), DocKey::new("refused").unwrap());
    load(&mut other, &key).await.unwrap();
    save(&mut other, &key, b"not a document").await.unwrap();
    let mut page = Page::new("refused");
    let button = || line.query_selector("button").unwrap();
    page.frames_until(|_| button().is_some()).await;
    assert_eq!(dom.active_element(), button());
    assert_eq!(button().unwrap().text_content().as_deref(), Some("Download a copy"));
    assert_ne!(line.text_content(), button().unwrap().text_content(), "why it isn't open stays");
    line.remove();
}

/// The page stops as the panic hook has it; what it says is added to the list returned.
fn stop() -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
    let said = std::rc::Rc::<std::cell::RefCell<Vec<String>>>::default();
    let hear = said.clone();
    assert!(crate::page_document::save_on_panic(unsaved_copies, move |text| hear.borrow_mut().push(text.to_string())));
    said
}

#[wasm_bindgen_test]
async fn a_stopped_pages_changes_are_among_the_copies_until_they_are_stored() {
    let mut page = Page::opened("stopped").await;
    page.edit();
    stop();
    assert_eq!(page.copies().len(), 1);
    until(|| page.copies().is_empty()).await;
    let next = Page::opened("stopped").await;
    assert_eq!(next.shell.fig.session.docs.iter().map(layers).collect::<Vec<_>>(), [1]);
}

#[wasm_bindgen_test]
async fn a_stopped_pages_changes_come_back_when_another_tab_changed_the_document() {
    let mut page = Page::opened("conflict").await;
    let mut other = tab();
    load(&mut other, &page.key).await.unwrap();
    let theirs = Session::new().execute("file.saveAs", &json!({"data": true})).unwrap()["data"].as_str().unwrap().to_string();
    let theirs = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, theirs).unwrap();
    save(&mut other, &page.key, &theirs).await.unwrap();
    page.edit();
    let said = stop();
    let before = said.borrow().len();
    until(|| said.borrow().len() > before).await;
    assert_eq!(page.copies().len(), 1, "the store refused the save");
    let mut next = Page::opened("conflict").await;
    next.frame();
    let s = &next.shell.fig.session;
    assert_eq!(s.docs.iter().map(layers).collect::<Vec<_>>(), [0, 1], "the stored document, and the changes it lacks");
}

/// The browser lists these fonts, each a family and what its `blob()` gives, in JavaScript: `font` is a real one's bytes.
async fn offer(page: &mut Page, fonts: &[(&str, &str)]) {
    let list: Vec<String> = fonts
        .iter()
        .map(|(family, blob)| format!("{{family: '{family}', style: 'Regular', postscriptName: '{family}-Regular', blob: () => {blob}}}"))
        .collect();
    let list = js_sys::Function::new_with_args("font", &format!("return Promise.resolve([{}])", list.join(",")));
    let real = figcraft_text::find_face(REAL, "Regular").filter(|f| f.family == REAL).unwrap();
    let font = js_sys::Uint8Array::from(real.bytes.data());
    let list = list.bind1(&wasm_bindgen::JsValue::NULL, &font);
    js_sys::Reflect::set(&web_sys::window().unwrap(), &"queryLocalFonts".into(), &list).unwrap();
    crate::local_fonts::ask(page.ctx.clone());
    page.frames_until(|_| fonts.iter().all(|(family, _)| figcraft_text::has_family(family))).await;
}

/// A font the app has, in which text has another width than in the one that draws for a missing font.
const REAL: &str = "Figtree";

/// New text in `family`, in the file shown.
fn text_in(page: &mut Page, family: &str) -> NodeId {
    let session = &mut page.shell.fig.session;
    session.execute("text.create", &json!({"text": "Hello", "props": {"fontFamily": family}})).unwrap();
    let doc = session.doc().unwrap();
    *doc.get(doc.pages[0]).unwrap().children.last().unwrap()
}

/// A file opened between two fonts of a batch is fitted with the others, even if the last one can't be read.
#[wasm_bindgen_test]
async fn a_file_opened_while_fonts_are_read_is_refitted_too() {
    let mut page = Page::opened("opened between").await;
    offer(&mut page, &[("Quick", "Promise.resolve(new Blob([font]))"), ("Slow", "new Promise((_, refuse) => setTimeout(refuse, 300))")]).await;
    text_in(&mut page, "Quick");
    text_in(&mut page, "Slow");
    page.frames_until(|_| !figcraft_text::local_only("Quick")).await;
    page.frame();
    assert!(crate::local_fonts::coming(), "the other is still being read");
    page.shell.fig.session.execute("file.new", &json!({})).unwrap();
    let text = text_in(&mut page, "Quick");
    page.shell.fig.session.doc_mut().unwrap().get_mut(text).unwrap().width = 7.0;
    page.frames_until(|p| p.shell.fig.session.doc().unwrap().get(text).unwrap().width != 7.0).await;
}

/// Text on a page not shown that fits the stand-in font it draws in: when that comes, the file is as it was, with nothing
/// to save or undo.
#[wasm_bindgen_test]
async fn a_font_that_text_fits_already_changes_nothing_when_it_comes() {
    let mut page = Page::opened("fits already").await;
    offer(&mut page, &[("Late", "new Promise(done => setTimeout(() => done(new Blob([font])), 100))")]).await;
    figcraft_text::set_stand_in("Not Here", &[REAL.into()]).unwrap();
    text_in(&mut page, "Not Here");
    let session = &mut page.shell.fig.session;
    session.execute("page.add", &json!({})).unwrap();
    session.execute("page.select", &json!({"index": 1})).unwrap();
    page.frames_until(|p| !p.shell.fig.session.ds().unwrap().is_dirty()).await;
    let state = |p: &Page| (p.shell.fig.session.ds().unwrap().document_itself().clone(), p.shell.fig.session.ds().unwrap().history.undo.len());
    let (doc, undo) = state(&page);
    // The same font, still to be read.
    figcraft_text::set_stand_in("Not Here", &["Late".into()]).unwrap();
    assert!(!crate::local_fonts::coming());

    page.shell.to_refit = vec![page.shell.fig.session.ds().unwrap().uid];
    page.frame();
    assert!(crate::local_fonts::coming(), "the refit asked for it");
    page.frames_until(|p| p.shell.to_refit.is_empty()).await;
    assert!(!figcraft_text::local_only("Late") && figcraft_text::has_family("Late"), "it came");
    let (after, undo_after) = state(&page);
    assert!(std::sync::Arc::ptr_eq(&doc, &after) && undo == undo_after, "the file changed");
    assert!(!page.shell.fig.session.ds().unwrap().is_dirty());
}

/// Text on a page not shown, in a stand-in font that only the refit asks for: its box stays until
/// that font is read, and is fitted to what draws when it can't be.
#[wasm_bindgen_test]
async fn a_refit_waits_for_the_fonts_it_asks_for_even_those_that_cant_be_read() {
    let mut page = Page::opened("fonts").await;
    offer(&mut page, &[("Unreadable", "new Promise((_, refuse) => setTimeout(refuse, 100))")]).await;

    let session = &mut page.shell.fig.session;
    session.execute("text.create", &json!({"text": "Hello", "props": {"fontFamily": "Not Installed"}})).unwrap();
    session.execute("page.add", &json!({})).unwrap();
    session.execute("page.select", &json!({"index": 1})).unwrap();
    figcraft_text::set_stand_in("Not Installed", &["Unreadable".into()]).unwrap();
    let doc = session.doc_mut().unwrap();
    let text = doc.get(doc.pages[0]).unwrap().children[0];
    doc.get_mut(text).unwrap().width = 7.0;
    let width = move |p: &Page| p.shell.fig.session.doc().unwrap().get(text).unwrap().width;

    page.shell.to_refit = vec![page.shell.fig.session.ds().unwrap().uid];
    page.frame();
    assert!(crate::local_fonts::coming(), "the refit asked for it");
    assert_eq!(width(&page), 7.0);
    page.frames_until(|p| p.shell.to_refit.is_empty()).await;
    assert_ne!(width(&page), 7.0);
}
