//! The browser's [`DocumentStore`]: an IndexedDB database of this page's origin. Each document is one
//! record under its key, `{ name, updatedMs, bytes, id, revision }` (`bytes`: an `ArrayBuffer` of the
//! `.figcraft` file; `id` and `revision`: its [`Stamp`], the revision 0 when missing), so a page of the
//! same origin can list its documents and delete one. `packaging/web/README.md` describes it for those
//! pages.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use figcraft_engine::doc::NodeGuid;
use figcraft_ui_egui::document_store::{DocKey, DocumentStore, Revisions, Stamp, StoreError, StoreReply, Ticket, Tickets};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::document_record::{self, readable, saved};

const DATABASE: &str = "figcraft-documents";
const DOCUMENTS: &str = "documents";
const NAME: &str = "name";
const UPDATED_MS: &str = "updatedMs";
const BYTES: &str = "bytes";
const ID: &str = "id";
const REVISION: &str = "revision";
/// How often a database without the documents' store is opened again to add it: another page can
/// change it in between.
const UPGRADES: usize = 5;

#[cfg(test)]
pub(crate) mod tests;

type Answer = Result<StoreReply, StoreError>;

/// Cheap to clone: every clone is the same store.
#[derive(Clone)]
pub struct IndexedDbStore(Rc<Shared>);

struct Shared {
    ctx: egui::Context,
    /// The open database (`None` until first used, and after the browser closed it).
    db: RefCell<Option<web_sys::IdbDatabase>>,
    tickets: RefCell<Tickets>,
    answers: RefCell<Vec<(Ticket, Answer)>>,
    revisions: RefCell<Revisions>,
    /// How many saves have no answer yet.
    saving: Cell<usize>,
    /// Called with each answer in place of a frame, once the app has stopped.
    told: RefCell<Option<Rc<dyn Fn()>>>,
}

impl IndexedDbStore {
    /// A store that wakes `ctx` for a frame with each answer.
    pub fn new(ctx: egui::Context) -> Self {
        Self(Rc::new(Shared {
            ctx,
            db: RefCell::default(),
            tickets: RefCell::default(),
            answers: RefCell::default(),
            revisions: RefCell::default(),
            saving: Cell::default(),
            told: RefCell::default(),
        }))
    }

    /// From now on call `told` with each answer: no frame runs any more.
    pub fn tell(&self, told: Rc<dyn Fn()>) {
        self.0.told.replace(Some(told));
    }

    /// Whether a save has not been answered yet.
    pub fn saving(&self) -> bool {
        self.0.saving.get() > 0
    }

    fn answer(&self, work: impl Future<Output = Answer> + 'static) -> Ticket {
        let ticket = self.0.tickets.borrow_mut().issue();
        let shared = self.0.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let answer = work.await;
            shared.answers.borrow_mut().push((ticket, answer));
            let told = shared.told.borrow().clone();
            match told {
                Some(told) => told(),
                None => shared.ctx.request_repaint(),
            }
        });
        ticket
    }
}

impl DocumentStore for IndexedDbStore {
    fn load(&mut self, key: &DocKey) -> Ticket {
        let (shared, key) = (self.0.clone(), key.clone());
        self.answer(async move { shared.load(&key).await })
    }

    fn save(&mut self, key: &DocKey, name: &str, bytes: Vec<u8>) -> Ticket {
        let begun = self.0.begin(key, name, bytes);
        let shared = self.0.clone();
        shared.saving.update(|n| n + 1);
        self.answer(async move {
            let answer = match begun {
                Ok(save) => save.await,
                Err(e) => Err(e),
            };
            shared.saving.update(|n| n - 1);
            answer
        })
    }

    fn poll(&mut self) -> Vec<(Ticket, Answer)> {
        self.0.answers.take()
    }
}

impl Shared {
    /// Begin a save here when the database is open: a page that is closing has no later.
    fn begin(self: &Rc<Self>, key: &DocKey, name: &str, bytes: Vec<u8>) -> Result<impl Future<Output = Answer> + use<>, StoreError> {
        readable(Some(bytes.len() as f64))?;
        let record = record(name, &bytes).map_err(|e| failed(&e))?;
        // The browser has its own copy now.
        drop(bytes);
        let open = self.db.borrow().clone();
        let begun = open.map(|db| self.replace(&db, key, &record));
        let (shared, key) = (self.clone(), key.clone());
        Ok(async move {
            let replaced = match begun {
                Some(replaced) => replaced,
                None => {
                    let db = shared.database().await?;
                    shared.replace(&db, &key, &record)
                }
            };
            replaced?.await
        })
    }

    async fn load(self: &Rc<Self>, key: &DocKey) -> Answer {
        let db = self.database().await?;
        let request = self
            .documents(&db, web_sys::IdbTransactionMode::Readonly)
            .and_then(|t| t.object_store(DOCUMENTS))
            .and_then(|s| s.get(&key.as_str().into()))
            .map_err(|e| failed(&e))?;
        let record = done(&request).await.map_err(|e| failed(&e))?;
        self.revisions.borrow_mut().note(key, stamp(&record));
        if record.is_undefined() {
            return Ok(StoreReply::Loaded(None));
        }
        let file = field(&record, BYTES).and_then(|b| b.dyn_into::<js_sys::ArrayBuffer>().ok());
        // Before it is copied in: wasm's memory never shrinks.
        readable(file.as_ref().map(|f| f64::from(f.byte_length())))?;
        Ok(StoreReply::Loaded(file.map(|f| js_sys::Uint8Array::new(&f).to_vec())))
    }

    /// [`documents`] of the open database. A connection that is gone, which the browser may not have
    /// said, is let go: the next request opens the database again.
    fn documents(&self, db: &web_sys::IdbDatabase, mode: web_sys::IdbTransactionMode) -> Result<web_sys::IdbTransaction, JsValue> {
        documents(db, mode).inspect_err(|e| {
            if named(e, "InvalidStateError") {
                self.db.replace(None);
            }
        })
    }

    /// Put `record` in the place of `key`'s if that is still the one this page last loaded or saved.
    /// Reading and writing are one transaction, so no other page's save comes between them.
    fn replace(
        self: &Rc<Self>,
        db: &web_sys::IdbDatabase,
        key: &DocKey,
        record: &JsValue,
    ) -> Result<impl Future<Output = Answer> + use<>, StoreError> {
        let transaction = self.documents(db, web_sys::IdbTransactionMode::Readwrite).map_err(|e| failed(&e))?;
        let store = transaction.object_store(DOCUMENTS).map_err(|e| failed(&e))?;
        let request = store.get(&key.as_str().into()).map_err(|e| failed(&e))?;
        let outcome = Rc::new(Cell::new(None));
        let write = {
            let (shared, key, record, outcome) = (self.clone(), key.clone(), record.clone(), outcome.clone());
            let (request, transaction) = (request.clone(), transaction.clone());
            Closure::<dyn FnMut()>::new(move || {
                let wrote = request.result().map_err(|e| failed(&e)).and_then(|kept| {
                    let next = shared.revisions.borrow().next(&key, stamp(&kept).as_ref(), || NodeGuid::fresh().to_string())?;
                    put(&transaction, &store, &key, &record, &next).map_err(|e| failed(&e))?;
                    Ok(next)
                });
                if wrote.is_err() {
                    // Already over at worst, with nothing written.
                    let _ = transaction.abort();
                }
                outcome.set(Some(wrote));
            })
        };
        request.set_onsuccess(Some(write.as_ref().unchecked_ref()));
        let ended = committed(&transaction);
        let (shared, key) = (self.clone(), key.clone());
        Ok(async move {
            let ended = ended.await;
            request.set_onsuccess(None);
            drop(write);
            let stamp = saved(outcome.take(), ended)?;
            shared.revisions.borrow_mut().note(&key, Some(stamp));
            Ok(StoreReply::Saved)
        })
    }

    /// The database, opened (and made) when it isn't open. Opened at whatever version it has: one
    /// made without the documents' store, by a page that only looked, gets the store at the next.
    async fn database(self: &Rc<Self>) -> Result<web_sys::IdbDatabase, StoreError> {
        if let Some(db) = self.db.borrow().clone() {
            return Ok(db);
        }
        let mut version = None;
        for _ in 0..UPGRADES {
            let db = match open(version).await {
                // Another page upgraded it first.
                Err(e) if version.is_some() && named(&e, "VersionError") => {
                    version = None;
                    continue;
                }
                opened => opened.map_err(|e| StoreError::Unavailable(describe(&e)))?,
            };
            if db.object_store_names().contains(DOCUMENTS) {
                // Records under keys of their own are a layout this version doesn't know.
                let ours = documents(&db, web_sys::IdbTransactionMode::Readonly).and_then(|t| t.object_store(DOCUMENTS)).and_then(|s| s.key_path());
                if !ours.map_err(|e| failed(&e))?.is_null() {
                    db.close();
                    return Err(StoreError::Newer);
                }
                self.keep(&db);
                return Ok(db);
            }
            version = Some(db.version() + 1.0);
            db.close();
        }
        Err(StoreError::Unavailable("other pages keep changing the document database".into()))
    }

    /// Keep `db` open until the browser closes it or another page wants to change or delete the
    /// database; the next request opens it again.
    fn keep(self: &Rc<Self>, db: &web_sys::IdbDatabase) {
        let shared = Rc::downgrade(self);
        let gone = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
            if let Some(db) = e.target().and_then(|t| t.dyn_into::<web_sys::IdbDatabase>().ok()) {
                db.close();
            }
            if let Some(shared) = shared.upgrade() {
                shared.db.replace(None);
            }
        });
        let gone = gone.into_js_value();
        db.set_onversionchange(Some(gone.unchecked_ref()));
        db.set_onclose(Some(gone.unchecked_ref()));
        self.db.replace(Some(db.clone()));
    }
}

/// Open the database, at `version` or as it is, with the documents' store when this makes or
/// upgrades it. An upgrade waits for every other page to close its connection: one that doesn't
/// fails this, and the next try has to wait for that page.
async fn open(version: Option<f64>) -> Result<web_sys::IdbDatabase, JsValue> {
    let factory = web_sys::window().map(|w| w.indexed_db()).transpose()?.flatten().ok_or("the browser offers none")?;
    let request = match version {
        Some(version) => factory.open_with_f64(DATABASE, version),
        None => factory.open(DATABASE),
    }?;
    let made = request.clone();
    let make = Closure::<dyn FnMut()>::new(move || {
        // Only logged: the database then opens without the store, and `database` tries again.
        let db = made.result().ok().and_then(|db| db.dyn_into::<web_sys::IdbDatabase>().ok());
        if let Some(Err(e)) = db.map(|db| db.create_object_store(DOCUMENTS)) {
            log::error!("couldn't make the document database: {e:?}");
        }
    });
    request.set_onupgradeneeded(Some(make.as_ref().unchecked_ref()));
    let answered = JsFuture::from(js_sys::Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
        request.set_onblocked(Some(&reject));
    }));
    let failed = answered.await.err();
    if failed.is_some_and(|e| e.dyn_ref::<web_sys::Event>().is_some_and(|e| e.type_() == "blocked")) {
        // The upgrade still happens once the other page is gone; nothing waits for its connection.
        let late = request.clone();
        let close = Closure::once_into_js(move || {
            if let Some(db) = late.result().ok().and_then(|db| db.dyn_into::<web_sys::IdbDatabase>().ok()) {
                db.close();
            }
        });
        request.set_onsuccess(Some(close.unchecked_ref()));
        make.forget();
        return Err("another page keeps the database open".into());
    }
    request.set_onupgradeneeded(None);
    result(&request)?.dyn_into()
}

fn documents(db: &web_sys::IdbDatabase, mode: web_sys::IdbTransactionMode) -> Result<web_sys::IdbTransaction, JsValue> {
    db.transaction_with_str_and_mode(DOCUMENTS, mode)
}

/// A document's record without its stamp, which only the save itself knows.
fn record(name: &str, bytes: &[u8]) -> Result<JsValue, JsValue> {
    let record = js_sys::Object::new();
    js_sys::Reflect::set(&record, &NAME.into(), &name.into())?;
    js_sys::Reflect::set(&record, &UPDATED_MS.into(), &js_sys::Date::now().into())?;
    js_sys::Reflect::set(&record, &BYTES.into(), &js_sys::Uint8Array::from(bytes).buffer())?;
    Ok(record.into())
}

fn put(transaction: &web_sys::IdbTransaction, store: &web_sys::IdbObjectStore, key: &DocKey, record: &JsValue, stamp: &Stamp) -> Result<(), JsValue> {
    if let Some(id) = &stamp.id {
        js_sys::Reflect::set(record, &ID.into(), &id.into())?;
    }
    js_sys::Reflect::set(record, &REVISION.into(), &document_record::revision(stamp).into())?;
    store.put_with_key(record, &key.as_str().into())?;
    // Committed here, not when this task ends: a page that is closing has no later. Called by name:
    // the web API is current, but web-sys marks its own binding deprecated, without a reason.
    js_sys::Reflect::get(transaction, &"commit".into())?.dyn_into::<js_sys::Function>()?.call0(transaction)?;
    Ok(())
}

/// The stamp of a kept `record`, `None` when nothing is kept.
fn stamp(record: &JsValue) -> Option<Stamp> {
    let id = || field(record, ID).and_then(|id| id.as_string());
    (!record.is_undefined()).then(|| document_record::stamp(id(), field(record, REVISION).and_then(|r| r.as_f64())))
}

fn field(record: &JsValue, name: &str) -> Option<JsValue> {
    js_sys::Reflect::get(record, &name.into()).ok()
}

/// `request`'s result once it succeeds, its error if it fails. Listens at once, not when awaited.
fn done(request: &web_sys::IdbRequest) -> impl Future<Output = Result<JsValue, JsValue>> + use<> {
    let answered = JsFuture::from(js_sys::Promise::new(&mut |resolve, reject| {
        request.set_onsuccess(Some(&resolve));
        request.set_onerror(Some(&reject));
    }));
    let request = request.clone();
    async move {
        // Which of the two it was, the request says too.
        let _ = answered.await;
        request.set_onsuccess(None);
        request.set_onerror(None);
        result(&request)
    }
}

/// What the ended `request` gave.
fn result(request: &web_sys::IdbRequest) -> Result<JsValue, JsValue> {
    match request.error()? {
        Some(e) => Err(e.into()),
        None => request.result(),
    }
}

/// Once `transaction` is in the database; its error if it was rolled back. Listens at once.
fn committed(transaction: &web_sys::IdbTransaction) -> impl Future<Output = Result<(), StoreError>> + use<> {
    let ended = JsFuture::from(js_sys::Promise::new(&mut |resolve, reject| {
        transaction.set_oncomplete(Some(&resolve));
        transaction.set_onabort(Some(&reject));
    }));
    let transaction = transaction.clone();
    async move {
        let rolled_back = ended.await.is_err();
        transaction.set_oncomplete(None);
        transaction.set_onabort(None);
        if rolled_back { Err(failed(&transaction.error().map_or(JsValue::NULL, JsValue::from))) } else { Ok(()) }
    }
}

fn named(e: &JsValue, name: &str) -> bool {
    e.dyn_ref::<web_sys::DomException>().is_some_and(|e| e.name() == name)
}

fn failed(e: &JsValue) -> StoreError {
    if named(e, "QuotaExceededError") { StoreError::QuotaExceeded } else { StoreError::Io(describe(e)) }
}

fn describe(e: &JsValue) -> String {
    e.dyn_ref::<web_sys::DomException>().map_or_else(|| format!("{e:?}"), |e| format!("{}: {}", e.name(), e.message()))
}
