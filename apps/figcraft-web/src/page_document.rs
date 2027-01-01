//! The page's own document: `data-document-key` on the canvas names one kept in the browser
//! ([`figcraft_ui_egui::document_store`]), which the page opens in place of the home screen and
//! saves as it changes; `data-document-name` is its name.

use figcraft_ui_egui::document_store::{DocKey, LastChanges, Opening, SaveState, document_name, stopped_message};

use crate::recovery::{Copies, Slot, add, take_out};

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
/// unsaved changes, or the store lacks some of the document.
pub fn asks_before_leaving(others: usize, stored: bool) -> bool {
    others > 0 || !stored
}

/// What the page's files came to as it stopped.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stopped {
    /// The document had changes the store lacked.
    pub at_risk: bool,
    /// How many other files had unsaved changes, and how many of those were kept for the next page.
    pub others: (usize, usize),
}

impl Stopped {
    /// How many files had unsaved changes and how many of them come back (`None`: not one);
    /// `kept`: the document does, from the store or from the recovery copies.
    pub fn count(self, kept: bool) -> (usize, Option<usize>) {
        let (others, kept_others) = self.others;
        let back = kept_others + usize::from(self.at_risk && kept);
        (others + usize::from(self.at_risk), (back > 0).then_some(back))
    }
}

/// What a page with a document of its own keeps for the next one once it stopped, in the list in
/// `slot`. The document joins the list only until the store has it: it would come back twice.
pub struct Rescue {
    stopped: Stopped,
    /// The document's copy, while it is in the list.
    copy: Option<String>,
    /// The copies of other files that didn't fit.
    left: Vec<String>,
}

impl Rescue {
    /// `at_risk`: the store lacks some of the document.
    pub fn keep(at_risk: bool, copies: Copies, slot: &impl Slot) -> Self {
        let copy = copies.document.filter(|copy| at_risk && add(vec![copy.clone()], slot).is_empty());
        let given = copies.files.len();
        let left = add(copies.files, slot);
        Self { stopped: Stopped { at_risk, others: (copies.others, given - left.len()) }, copy, left }
    }

    /// Where the document's last changes are; `stored`: the store has them, `saving`: a save that
    /// has not ended may still bring them there. Such a save is also what a file waits for that the
    /// document's copy left no room for.
    pub fn changes(&self, stored: bool, saving: bool) -> LastChanges {
        let safe = stored || self.copy.is_some() || !self.stopped.at_risk;
        if saving && (!safe || self.copy.is_some() && !self.left.is_empty()) {
            LastChanges::Saving
        } else if safe {
            LastChanges::Kept
        } else {
            LastChanges::Lost
        }
    }

    /// What the page says now. The first time the store has the document, its copy leaves the list,
    /// and what didn't fit before gets the room.
    pub fn says(&mut self, stored: bool, saving: bool, slot: &impl Slot) -> String {
        if stored && let Some(copy) = self.copy.take() {
            take_out(&copy, slot);
            let before = self.left.len();
            self.left = add(std::mem::take(&mut self.left), slot);
            self.stopped.others.1 += before - self.left.len();
        }
        let changes = self.changes(stored, saving);
        let (unsaved, kept) = self.stopped.count(changes == LastChanges::Kept);
        stopped_message(changes, unsaved, kept)
    }
}

#[cfg(target_arch = "wasm32")]
pub use page::{PageDocument, save_on_panic};

#[cfg(target_arch = "wasm32")]
mod page {
    use std::cell::RefCell;
    use std::rc::Rc;

    use figcraft_engine::Session;
    use figcraft_ui_egui::document_store::{
        Announcer, ConflictAnswer, DocKey, DocumentAutosave, LastChanges, SaveState, conflict_question, not_replaced_message, opening_message,
        save_state_badge,
    };
    use figcraft_ui_egui::i18n::{tr, trf};
    use figcraft_ui_egui::{Delivery, FigApp};
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen::closure::Closure;

    use super::{Leaving, Loading, Rescue, asks_before_leaving};
    use crate::document_store::IndexedDbStore;
    use crate::recovery::Copies;
    use crate::web::LocalSlot;

    /// Not on screen: the app is drawn on the canvas, which a screen reader sees nothing of.
    const HEARD_ONLY: &str = "position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%);white-space:nowrap";

    /// The page's document, kept in the browser. Clones are the same document.
    #[derive(Clone)]
    pub struct PageDocument(Rc<RefCell<Kept>>, Rc<str>);

    struct Kept {
        autosave: DocumentAutosave,
        store: IndexedDbStore,
        name: String,
        leaving: Leaving,
        loading: Loading,
        /// How many other tabs have unsaved changes, which leaving the page loses.
        others: usize,
        /// The conflict's question is put aside.
        later: bool,
        /// Once the page stopped.
        rescue: Option<Rescue>,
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
            let recovery_key = format!("{}:{}", crate::web::RECOVERY_KEY, key.as_str());
            let kept = Kept {
                autosave: DocumentAutosave::start(key, name.clone(), Box::new(store.clone())),
                store,
                name,
                leaving: Leaving::default(),
                loading: Loading::default(),
                others: 0,
                later: false,
                rescue: None,
                announcer: Announcer::default(),
                status: status_line(),
            };
            let document = Self(Rc::new(RefCell::new(kept)), recovery_key.into());
            document.save_before_leaving();
            DOCUMENT.with(|d| d.replace(Some(document.clone())));
            document
        }

        /// As every frame starts, hidden or not: open or save the document as it comes due. True in the
        /// frame it opened.
        pub fn frame(&self, s: &mut Session, ctx: &egui::Context) -> bool {
            let mut held = self.0.borrow_mut();
            let kept = &mut *held;
            let wait = kept.autosave.frame(s, now_secs());
            kept.followed(s, ctx, wait);
            let loading = kept.loading.next(kept.autosave.opening());
            if let Some(opening) = loading {
                crate::web::show_loading(opening.map(opening_message));
            }
            let state = kept.autosave.state();
            if let (Some(news), Some(status)) = (state.and_then(|state| kept.announcer.next(state)), &kept.status) {
                status.set_text_content(Some(news));
            }
            let leave = kept.leaving.next(state);
            let refused = loading.is_some() && kept.autosave.refused_file().is_some();
            // The browser may ask the page about leaving before this returns (`save_before_leaving`).
            drop(held);
            if refused {
                // Not in the frame: the canvas hears that it loses the focus.
                let document = self.clone();
                wasm_bindgen_futures::spawn_local(async move { document.offer_refused_file() });
            }
            if let Some(url) = leave {
                go(&url);
            }
            loading == Some(None)
        }

        /// Once the UI drew: note the edits made in it, so that leaving before the next frame asks and
        /// saves them.
        pub fn follow(&self, s: &Session, ctx: &egui::Context) {
            let mut kept = self.0.borrow_mut();
            let wait = kept.autosave.follow(s, now_secs());
            kept.followed(s, ctx, wait);
        }

        /// Where the panic hook keeps the files with unsaved changes: only a page of this document opens
        /// them again, for the key may tell one user's documents from another's.
        pub fn recovery_key(&self) -> &str {
            &self.1
        }

        /// The file the store keeps can't be opened here: a button downloads it as it is.
        fn offer_refused_file(&self) {
            let document = self.clone();
            crate::web::offer_on_loading(tr("Download a copy"), move || {
                let kept = document.0.borrow();
                let name = kept.file_name();
                let Some(Err(e)) = kept.autosave.refused_file().map(|file| crate::web::download(&name, file)) else { return };
                log::error!("couldn't download the document: {e:?}");
                crate::web::show_loading(Some(&trf("Couldn't download {name}", &[("name", &name)])));
                document.offer_refused_file();
            });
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
            if kept.autosave.not_replaced() {
                fig.toast_tr(not_replaced_message);
            }
            let asks = !kept.later && !kept.autosave.replacing();
            let Some(SaveState::Conflict(what)) = kept.autosave.state().filter(|_| asks) else { return };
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
                Some(ConflictAnswer::Reload) => kept.autosave.load_stored(),
                Some(ConflictAnswer::Later) => kept.later = true,
                None => {}
            }
        }

        /// The file name a Save of the tab `uid` goes under, when it is the page's document.
        pub fn file_name(&self, uid: u64) -> Option<String> {
            let kept = self.0.borrow();
            (kept.autosave.uid() == Some(uid)).then(|| kept.file_name())
        }

        /// Save what the tab `uid`, if it is the page's document, has unsaved in `s` now.
        pub fn save_now(&self, s: &Session, uid: u64, ctx: &egui::Context) -> Option<Delivery> {
            let mut kept = self.0.borrow_mut();
            (kept.autosave.uid() == Some(uid)).then(|| {
                kept.autosave.save_as_it_is(s, now_secs());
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
                let unsaved = document.0.try_borrow_mut().map_or(true, |mut held| {
                    let kept = &mut *held;
                    if let Some(rescue) = &kept.rescue {
                        return rescue.changes(kept.autosave.stored(), kept.store.saving()) == LastChanges::Saving;
                    }
                    kept.autosave.save_at_once(now_secs());
                    asks_before_leaving(kept.others, kept.autosave.stored())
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
    }

    impl Kept {
        /// The autosave followed `s`, and needs the next frame after `wait`.
        fn followed(&mut self, s: &Session, ctx: &egui::Context, wait: Option<f64>) {
            if let Some(wait) = wait {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            }
            self.others = self.autosave.others_unsaved(s);
        }

        /// What the page says now that it stopped; `saving`: a save may still end well.
        fn stopped(&mut self, saving: bool, slot: LocalSlot) -> String {
            let stored = self.autosave.stored();
            self.rescue.as_mut().map(|r| r.says(stored, saving, &slot)).unwrap_or_default()
        }

        fn file_name(&self) -> String {
            format!("{}.figcraft", self.name)
        }
    }

    /// The page stopped on an internal error: keep its files for the next page, `say` what becomes of
    /// them, then hand the store what it lacks of the document, and `say` it again as that ends.
    /// Keeping comes first: a second error, in the save for one, ends everything at once. `copies`
    /// gives the files with unsaved changes, the document in the tab it is given apart, for which it is
    /// told about how many bytes the file takes: a document too large for a copy goes straight to the
    /// store. False: the page has no document of its own.
    pub fn save_on_panic(copies: impl FnOnce(Option<u64>, u64) -> Copies, say: impl Fn(&str) + 'static) -> bool {
        let Some(document) = DOCUMENT.with(|d| d.try_borrow().ok().and_then(|d| d.clone())) else { return false };
        let slot = LocalSlot(document.recovery_key());
        // It stopped in the middle of looking after the document, which is then a file like the others.
        let Ok(mut held) = document.0.try_borrow_mut() else {
            say(&Rescue::keep(false, copies(None, 0), &slot).says(false, false, &slot));
            return true;
        };
        let kept = &mut *held;
        let at_risk = !kept.autosave.stored();
        kept.rescue = Some(Rescue::keep(at_risk, copies(kept.autosave.uid(), kept.autosave.file_size()), &slot));
        let may_save = !matches!(kept.autosave.state(), Some(SaveState::Conflict(_)));
        say(&kept.stopped(may_save, slot));
        kept.autosave.save_at_once_without_thumbnail(now_secs());
        let saving = kept.store.saving();
        say(&kept.stopped(saving, slot));
        let document = document.clone();
        kept.store.tell(Rc::new(move || {
            if let Ok(mut kept) = document.0.try_borrow_mut() {
                let saving = kept.store.saving();
                say(&kept.stopped(saving, LocalSlot(document.recovery_key())));
            }
        }));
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
    fn closing_asks_while_the_document_or_another_file_would_be_lost() {
        assert!(asks_before_leaving(1, true), "another file has unsaved changes");
        assert!(asks_before_leaving(0, false), "closing now loses the document");
        assert!(!asks_before_leaving(0, true));
    }

    #[test]
    fn a_stopped_page_counts_as_kept_only_what_comes_back() {
        let stopped = |at_risk, others| Stopped { at_risk, others };
        assert_eq!(stopped(true, (0, 0)).count(false), (1, None));
        assert_eq!(stopped(true, (0, 0)).count(true), (1, Some(1)));
        assert_eq!(stopped(true, (2, 0)).count(true), (3, Some(1)), "the others were lost");
        assert_eq!(stopped(true, (2, 2)).count(false), (3, Some(2)), "the document was lost");
        assert_eq!(stopped(false, (2, 2)).count(true), (2, Some(2)));
        assert_eq!(stopped(false, (0, 0)).count(true), (0, None));
    }

    /// Storage with room for this many bytes.
    struct Room(usize, std::cell::RefCell<Option<String>>);

    impl Slot for Room {
        fn read(&self) -> Option<String> {
            self.1.borrow().clone()
        }
        fn write(&self, list: &str) -> bool {
            let fits = list.len() <= self.0;
            if fits {
                self.1.replace(Some(list.to_string()));
            }
            fits
        }
    }

    impl Room {
        fn list(&self) -> Vec<String> {
            serde_json::from_str(&self.read().unwrap_or("[]".into())).unwrap()
        }
    }

    fn copies(document: Option<&str>, files: &[&str]) -> Copies {
        Copies { document: document.map(String::from), others: files.len(), files: files.iter().map(|f| f.to_string()).collect() }
    }

    #[test]
    fn a_stopped_page_keeps_its_document_until_the_store_has_it() {
        let slot = Room(100, Default::default());
        slot.write(r#"["theirs"]"#);
        let mut rescue = Rescue::keep(true, copies(Some("document"), &["other"]), &slot);
        assert_eq!(slot.list(), ["theirs", "document", "other"], "the store may never get it");
        // Whether the save runs, failed, or never began (a conflict).
        for saving in [true, false] {
            assert!(rescue.says(false, saving, &slot).contains("Reload the page to get your unsaved files back."));
            assert_eq!(slot.list().len(), 3);
        }
        // Another copy of the document there would open beside the stored one.
        assert!(rescue.says(true, false, &slot).contains("Reload the page to get your unsaved files back."));
        assert_eq!(slot.list(), ["theirs", "other"]);
    }

    #[test]
    fn a_document_the_store_has_leaves_no_copy() {
        let slot = Room(100, Default::default());
        let mut rescue = Rescue::keep(false, copies(Some("document"), &[]), &slot);
        assert!(slot.list().is_empty());
        assert!(rescue.says(true, false, &slot).contains("Reload the page to start again."));
    }

    #[test]
    fn a_stopped_page_never_says_to_reload_while_that_loses_its_document() {
        let slot = Room(12, Default::default());
        let mut rescue = Rescue::keep(true, copies(Some("a document over the room there is"), &["other"]), &slot);
        assert_eq!(slot.list(), ["other"]);
        let saving = rescue.says(false, true, &slot);
        assert!(saving.contains("Keep this page open") && !saving.contains("Reload"), "{saving}");
        let lost = rescue.says(false, false, &slot);
        assert!(lost.contains("couldn't be saved") && lost.contains("are kept") && !lost.contains("Reload"), "{lost}");
        assert!(rescue.says(true, false, &slot).contains("Reload the page to get your unsaved files back."));
    }

    #[test]
    fn a_file_the_documents_copy_left_no_room_for_gets_it_later() {
        let slot = Room(12, Default::default());
        let mut rescue = Rescue::keep(true, copies(Some("document"), &["other"]), &slot);
        assert_eq!(slot.list(), ["document"]);
        assert!(!rescue.says(false, true, &slot).contains("Reload"), "the other file is only here");
        assert!(rescue.says(false, false, &slot).contains("the browser had room for"));
        assert!(rescue.says(true, false, &slot).contains("Reload the page to get your unsaved files back."));
        assert_eq!(slot.list(), ["other"]);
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
