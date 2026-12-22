//! The page's own document: `data-document-key` on the canvas names one kept in the browser
//! ([`figcraft_ui_egui::document_store`]), which the page opens in place of the home screen and
//! saves as it changes; `data-document-name` is its name.

use figcraft_ui_egui::document_store::{DocKey, Opening, SaveState, document_name};

/// Which document the canvas's attributes say the page is for.
#[derive(Debug, PartialEq, Eq)]
pub enum Named {
    /// No key: the page is the app itself.
    Nothing,
    Document {
        key: DocKey,
        name: String,
    },
    /// A key no document can be kept under. The page opens nothing: work done in it would be lost.
    Unusable,
}

pub fn named(key: Option<&str>, name: Option<&str>) -> Named {
    match key.map(DocKey::new) {
        None => Named::Nothing,
        Some(None) => Named::Unusable,
        Some(Some(key)) => Named::Document { key, name: document_name(name) },
    }
}

/// Where the page goes once everything is saved.
#[derive(Debug, Default)]
pub struct Leaving(Option<String>);

impl Leaving {
    /// Go to `url` once everything is saved. Given back to go at once when saving fails or this was
    /// asked before: the browser then asks whether to leave.
    pub fn ask(&mut self, url: &str, state: Option<SaveState>) -> Option<String> {
        let waits = self.0.take().is_none() && matches!(state, Some(SaveState::Saving | SaveState::Saved));
        if !waits {
            return Some(url.to_string());
        }
        self.0 = Some(url.to_string());
        None
    }

    /// Saving came to `state`: where to go now, if anywhere. A save that failed ends the wait:
    /// leaving much later, when one works again, would come out of nowhere.
    pub fn next(&mut self, state: Option<SaveState>) -> Option<String> {
        if state == Some(SaveState::Saving) {
            return None;
        }
        self.0.take().filter(|_| state == Some(SaveState::Saved))
    }
}

/// What the page's loading line stands for, over the app until the document is open.
#[derive(Debug)]
pub struct Loading(Option<Opening>);

impl Default for Loading {
    /// The page starts with the line up, before any frame.
    fn default() -> Self {
        Self(Some(Opening::Reading))
    }
}

impl Loading {
    /// What the line must become now that the document is at `opening`: `Some(None)` takes it away,
    /// `None` leaves it.
    pub fn next(&mut self, opening: Option<Opening>) -> Option<Option<Opening>> {
        (std::mem::replace(&mut self.0, opening) != opening).then_some(opening)
    }
}

/// Whether the browser asks before the page goes away: `others` files besides the document have
/// unsaved changes, or the store lacks some of the document. `reloading`: the user chose the stored
/// version over this tab's. That answers for this once, whether the page goes or not.
pub fn asks_before_leaving(others: usize, stored: bool, reloading: &mut bool) -> bool {
    let reloading = std::mem::take(reloading);
    others > 0 || !(stored || reloading)
}

#[cfg(target_arch = "wasm32")]
pub use page::{PageDocument, save_on_panic};

#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::RefCell;
    use std::rc::Rc;

    use figcraft_engine::Session;
    use figcraft_ui_egui::document_store::{
        Announcer, ConflictAnswer, DocKey, DocumentAutosave, SaveState, conflict_question, opening_message, save_state_badge,
    };
    use figcraft_ui_egui::i18n::trf;
    use figcraft_ui_egui::{Delivery, FigApp, browser_stopped};
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    use super::{Leaving, Loading, asks_before_leaving};
    use crate::document_store::IndexedDbStore;

    /// Not on screen: the app is drawn on the canvas, which a screen reader sees nothing of.
    const HEARD_ONLY: &str = "position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap";

    /// The page's document, kept in the browser. Clones are the same document.
    #[derive(Clone)]
    pub struct PageDocument(Rc<RefCell<Kept>>);

    struct Kept {
        autosave: DocumentAutosave,
        store: IndexedDbStore,
        name: String,
        leaving: Leaving,
        loading: Loading,
        /// How many other tabs have unsaved changes, which nothing keeps, as of the last frame.
        others: usize,
        /// The conflict's question is put aside.
        later: bool,
        /// The user chose the stored document: the page's own changes go without another question.
        reloading: bool,
        /// The page stopped with changes of the document unsaved.
        at_risk: bool,
        announcer: Announcer,
        /// Says the save state out loud.
        status: Option<web_sys::Element>,
    }

    thread_local! {
        /// For the panic hook, which gets nothing passed.
        static DOCUMENT: RefCell<Option<PageDocument>> = const { RefCell::new(None) };
    }

    impl PageDocument {
        pub fn open(key: DocKey, name: String, ctx: &egui::Context) -> Self {
            let store = IndexedDbStore::new(ctx.clone());
            let document = Self(Rc::new(RefCell::new(Kept {
                autosave: DocumentAutosave::start(key, name.clone(), Box::new(store.clone())),
                store,
                name,
                leaving: Leaving::default(),
                loading: Loading::default(),
                others: 0,
                later: false,
                reloading: false,
                at_risk: false,
                announcer: Announcer::default(),
                status: status_line(),
            })));
            document.save_before_leaving();
            DOCUMENT.with(|d| d.replace(Some(document.clone())));
            document
        }

        /// Every frame, hidden or not: open or save the document as it comes due.
        pub fn frame(&self, s: &mut Session, ctx: &egui::Context) {
            let mut held = self.0.borrow_mut();
            let kept = &mut *held;
            if let Some(wait) = kept.autosave.frame(s, now_secs()) {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            }
            kept.others = kept.autosave.others_unsaved(s);
            if let Some(opening) = kept.loading.next(kept.autosave.opening()) {
                crate::web::show_loading(opening.map(opening_message));
            }
            let state = kept.autosave.state();
            if let (Some(news), Some(status)) = (state.and_then(|state| kept.announcer.next(state)), &kept.status) {
                status.set_text_content(Some(news));
            }
            let leave = kept.leaving.next(state);
            // The browser may ask the page about leaving before this returns (`save_before_leaving`).
            drop(held);
            if let Some(url) = leave {
                go(&url);
            }
        }

        /// The document is on screen (not while it is read, or can't be).
        pub fn is_open(&self) -> bool {
            self.0.borrow().autosave.opening().is_none()
        }

        pub fn show_state(&self, fig: &mut FigApp, ctx: &egui::Context) {
            let mut held = self.0.borrow_mut();
            let kept = &mut *held;
            if let Some(state) = kept.autosave.state_in_front(&fig.session)
                && save_state_badge(ctx, state, fig.ui.mirrored)
            {
                kept.later = false;
            }
            let Some(SaveState::Conflict(what)) = kept.autosave.state().filter(|_| !kept.later) else { return };
            match conflict_question(ctx, what) {
                Some(ConflictAnswer::Download) => {
                    let name = kept.file_name();
                    let sent = match kept.autosave.copy() {
                        Some(Ok(bytes)) => crate::web::download(&name, &bytes).map_err(|e| format!("{e:?}")),
                        Some(Err(e)) => Err(e.to_string()),
                        None => Err("it isn't open".into()),
                    };
                    if let Err(e) = sent {
                        log::error!("couldn't download the document: {e}");
                        fig.toast(trf("Couldn't download {name}", &[("name", &name)]));
                    }
                }
                Some(ConflictAnswer::Reload) => {
                    kept.reloading = true;
                    drop(held);
                    if let Some(Err(e)) = web_sys::window().map(|w| w.location().reload()) {
                        log::error!("couldn't load the page again: {e:?}");
                    }
                }
                Some(ConflictAnswer::Later) => kept.later = true,
                None => {}
            }
        }

        /// The file name a Save of the tab `uid` goes under, when it is the page's document.
        pub fn file_name(&self, uid: u64) -> Option<String> {
            let kept = self.0.borrow();
            (kept.autosave.uid() == Some(uid)).then(|| kept.file_name())
        }

        /// Save at the next frame what the tab `uid`, if it is the page's document, has unsaved.
        pub fn save_now(&self, uid: u64, ctx: &egui::Context) -> Option<Delivery> {
            let mut kept = self.0.borrow_mut();
            (kept.autosave.uid() == Some(uid)).then(|| {
                kept.autosave.save_now();
                kept.later = false;
                ctx.request_repaint();
                match kept.autosave.state() {
                    Some(SaveState::Saved) => Delivery::Saved,
                    Some(SaveState::Conflict(_)) => Delivery::Refused,
                    _ => Delivery::Pending,
                }
            })
        }

        /// Go to `url` once everything is saved ([`Leaving`]).
        pub fn leave_for(&self, url: &str, ctx: &egui::Context) {
            let mut kept = self.0.borrow_mut();
            let state = kept.autosave.state();
            let now = kept.leaving.ask(url, state);
            drop(kept);
            match now {
                Some(url) => go(&url),
                None => {
                    self.0.borrow_mut().autosave.save_now();
                    ctx.request_repaint();
                }
            }
        }

        /// Save as the page is hidden or closed: a hidden page may never run again. Closing with
        /// changes unsaved asks first, those of other tabs too.
        fn save_before_leaving(&self) {
            let Some(window) = web_sys::window() else { return };
            let document = self.clone();
            let listener = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
                let hidden = web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden());
                if e.type_() == "visibilitychange" && !hidden {
                    return;
                }
                // The page's last moments can come in the middle of a frame that stopped.
                let unsaved = document.0.try_borrow_mut().map_or(true, |mut kept| {
                    kept.autosave.save_at_once(now_secs());
                    let stored = kept.autosave.stored();
                    asks_before_leaving(kept.others, stored, &mut kept.reloading)
                });
                if unsaved && let Some(e) = e.dyn_ref::<web_sys::BeforeUnloadEvent>() {
                    e.prevent_default();
                    e.set_return_value("unsaved");
                }
            });
            let listener = listener.into_js_value();
            let listen = |target: &web_sys::EventTarget, kind: &str| {
                if let Err(e) = target.add_event_listener_with_callback(kind, listener.unchecked_ref()) {
                    log::error!("couldn't listen for {kind}: {e:?}");
                }
            };
            listen(&window, "beforeunload");
            listen(&window, "pagehide");
            if let Some(page) = window.document() {
                listen(&page, "visibilitychange");
            }
        }

        /// What the page says now that it stopped: its document counts as kept only once the store
        /// has all of it, other tabs' changes never.
        fn stopped(&self) -> String {
            self.0.try_borrow_mut().map_or_else(|_| browser_stopped(1, None), |mut kept| kept.stopped())
        }
    }

    impl Kept {
        fn stopped(&mut self) -> String {
            let kept = (self.at_risk && self.autosave.stored()).then_some(1);
            browser_stopped(self.others + usize::from(self.at_risk), kept)
        }

        fn file_name(&self) -> String {
            format!("{}.figcraft", self.name)
        }
    }

    /// The page stopped on an internal error: hand the browser what isn't saved, and `say` what
    /// becomes of it, again once the browser has it. False: the page has no document of its own.
    pub fn save_on_panic(say: impl Fn(&str) + 'static) -> bool {
        let Some(document) = DOCUMENT.with(|d| d.try_borrow().ok().and_then(|d| d.clone())) else { return false };
        if let Ok(mut kept) = document.0.try_borrow_mut() {
            kept.at_risk = !kept.autosave.stored();
            kept.autosave.save_at_once(now_secs());
            say(&kept.stopped());
            let document = document.clone();
            kept.store.tell(Rc::new(move || say(&document.stopped())));
        } else {
            say(&document.stopped());
        }
        true
    }

    /// The page's line for the save state, for screen readers.
    fn status_line() -> Option<web_sys::Element> {
        let page = web_sys::window()?.document()?;
        let line = page.create_element("div").ok()?;
        line.set_attribute("role", "status").ok()?;
        line.dyn_ref::<web_sys::HtmlElement>()?.style().set_css_text(HEARD_ONLY);
        page.body()?.append_child(&line).ok()?;
        Some(line)
    }

    fn go(url: &str) {
        if let Some(Err(e)) = web_sys::window().map(|w| w.location().set_href(url)) {
            log::error!("couldn't go to {url}: {e:?}");
        }
    }

    /// Monotonic, unlike the date.
    fn now_secs() -> f64 {
        web_sys::window().and_then(|w| w.performance()).map_or(0.0, |p| p.now() / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use figcraft_ui_egui::document_store::Conflict;

    use super::*;

    #[test]
    fn a_page_without_a_key_is_the_app_itself() {
        assert_eq!(named(None, None), Named::Nothing);
        assert_eq!(named(None, Some("Poster")), Named::Nothing);
    }

    #[test]
    fn a_key_names_the_document_and_a_missing_name_has_a_stand_in() {
        let document = |name: &str| Named::Document { key: DocKey::new("user/design").unwrap(), name: name.into() };
        assert_eq!(named(Some("user/design"), Some(" Poster ")), document("Poster"));
        assert_eq!(named(Some("user/design"), None), document("Untitled"));
    }

    #[test]
    fn a_key_nothing_can_be_kept_under_is_not_the_app_itself() {
        assert_eq!(named(Some(""), Some("Poster")), Named::Unusable);
        assert_eq!(named(Some("a\nb"), None), Named::Unusable);
    }

    #[test]
    fn the_loading_line_goes_when_the_document_is_open_before_the_first_frame() {
        assert_eq!(Loading::default().next(None), Some(None));
        let mut loading = Loading::default();
        assert_eq!(loading.next(Some(Opening::Reading)), None);
        assert_eq!(loading.next(Some(Opening::Retrying)), Some(Some(Opening::Retrying)));
        assert_eq!(loading.next(None), Some(None));
        assert_eq!(loading.next(None), None);
    }

    #[test]
    fn a_cancelled_reload_does_not_silence_the_next_close() {
        let mut reloading = true;
        assert!(asks_before_leaving(1, false, &mut reloading), "another file has unsaved changes");
        assert!(asks_before_leaving(0, false, &mut reloading), "the user stayed, and closing now loses the document");
        assert!(!asks_before_leaving(0, false, &mut true), "the user chose the stored version");
    }

    #[test]
    fn leaving_waits_for_the_save_running_and_not_for_one_that_fails() {
        let (go, saving) = (Some("https://example.com".to_string()), Some(SaveState::Saving));
        let mut leaving = Leaving::default();
        assert_eq!(leaving.ask("https://example.com", saving), None);
        assert_eq!(leaving.next(saving), None);
        assert_eq!(leaving.next(Some(SaveState::Saved)), go);
        assert_eq!(leaving.next(Some(SaveState::Saved)), None, "left twice");

        for failed in [SaveState::Failing(Default::default()), SaveState::Conflict(Conflict::Changed)] {
            assert_eq!(leaving.ask("https://example.com", saving), None);
            assert_eq!(leaving.next(Some(failed)), None);
            assert_eq!(leaving.next(Some(SaveState::Saved)), None, "left long after the save failed");
            assert_eq!(leaving.ask("https://example.com", Some(failed)), go);
        }
    }

    #[test]
    fn a_leave_the_browser_was_asked_about_does_not_happen_later() {
        let mut leaving = Leaving::default();
        assert_eq!(leaving.ask("https://example.com", Some(SaveState::Saving)), None);
        assert!(leaving.ask("https://example.com", Some(SaveState::Saving)).is_some(), "asked twice goes at once");
        assert_eq!(leaving.next(Some(SaveState::Saved)), None, "left after the user chose to stay");
    }
}
