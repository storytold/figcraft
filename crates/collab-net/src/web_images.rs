//! The browser's cache of the images it has seen in live sessions, by content hash, in IndexedDB
//! (`figcraft-images`, store `images`: the encoded bytes under their sha256 key). A file opened
//! again then comes without the images this browser already has ([`message::IMAGE_CACHE`]): the
//! connection ([`Driver`]) looks them up here, asks the server for the rest and keeps what it gets.
//!
//! Everything is best effort: a browser without IndexedDB (or one that refuses it, as some private
//! windows do) finds nothing and keeps nothing, and the server sends every image as before. Only
//! bytes that hash to their key are kept (the connection checks them first). What is read back is
//! copied out only if it is as long as the welcome says ([`Lookup`]), and checked again by the
//! connection: an entry that is no longer what its key names is asked of the server and kept anew.
//!
//! [`message::IMAGE_CACHE`]: figcraft_collab::message::IMAGE_CACHE
//! [`Driver`]: crate::driver::Driver

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use web_sys::{IdbDatabase, IdbOpenDbRequest, IdbRequest, IdbTransactionMode};

use crate::driver::{ImageStore, Lookup};

const DB_NAME: &str = "figcraft-images";
const DB_VERSION: u32 = 1;
const STORE: &str = "images";

/// Images by key, with their bytes.
type Images = Vec<(String, Arc<Vec<u8>>)>;

/// What waits for the database to open.
type Waiting = Vec<Box<dyn FnOnce(Option<&IdbDatabase>)>>;

/// What waits for the database, and what it is once opened.
enum Db {
    Unopened,
    Opening(Waiting),
    Open(IdbDatabase),
    Unavailable,
}

thread_local! {
    static DB: RefCell<Db> = const { RefCell::new(Db::Unopened) };
}

/// Run `f` with the database once it is open (`None`: this browser has none to give).
fn with_db(f: impl FnOnce(Option<&IdbDatabase>) + 'static) {
    enum Now {
        Run(Option<IdbDatabase>),
        Wait,
        Open,
    }
    let now = DB.with(|cell| {
        let mut db = cell.borrow_mut();
        match &*db {
            Db::Open(d) => Now::Run(Some(d.clone())),
            Db::Unavailable => Now::Run(None),
            Db::Opening(_) => Now::Wait,
            Db::Unopened => {
                *db = Db::Opening(Vec::new());
                Now::Open
            }
        }
    });
    match now {
        Now::Run(d) => f(d.as_ref()),
        Now::Wait | Now::Open => {
            DB.with(|cell| {
                if let Db::Opening(waiting) = &mut *cell.borrow_mut() {
                    waiting.push(Box::new(f));
                }
            });
            if matches!(now, Now::Open) {
                open();
            }
        }
    }
}

/// The database is open (or can't be): run what waited for it.
fn settle(db: Option<IdbDatabase>) {
    let waiting = DB.with(|cell| {
        let next = match &db {
            Some(d) => Db::Open(d.clone()),
            None => Db::Unavailable,
        };
        match std::mem::replace(&mut *cell.borrow_mut(), next) {
            Db::Opening(w) => w,
            _ => Vec::new(),
        }
    });
    for f in waiting {
        f(db.as_ref());
    }
}

fn open() {
    let request = web_sys::window().and_then(|w| w.indexed_db().ok().flatten()).and_then(|f| f.open_with_u32(DB_NAME, DB_VERSION).ok());
    let Some(request) = request else {
        log::info!("live session: this browser has no IndexedDB; images aren't kept between visits");
        return settle(None);
    };
    let req = request.clone();
    let upgrade = Closure::once_into_js(move || {
        if let Some(db) = result_of(&req).and_then(|r| r.dyn_into::<IdbDatabase>().ok())
            && !db.object_store_names().contains(STORE)
            && let Err(e) = db.create_object_store(STORE)
        {
            log::warn!("live session: couldn't make the image cache's store: {e:?}");
        }
    });
    let req = request.clone();
    let success = Closure::once_into_js(move || settle(result_of(&req).and_then(|r| r.dyn_into::<IdbDatabase>().ok())));
    let failure = Closure::once_into_js(move || {
        log::info!("live session: the browser refused the image cache; images aren't kept between visits");
        settle(None);
    });
    request.set_onupgradeneeded(Some(upgrade.unchecked_ref()));
    request.set_onsuccess(Some(success.unchecked_ref()));
    request.set_onerror(Some(failure.unchecked_ref()));
}

fn result_of(req: &IdbOpenDbRequest) -> Option<JsValue> {
    req.result().ok()
}

/// Run `f` from the event loop, never inside the call that asks for it (the connection that asked
/// is busy until that call returns).
fn later(f: impl FnOnce() + 'static) {
    let cb = Closure::once_into_js(f);
    if let Some(w) = web_sys::window() {
        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 0);
    }
}

/// One connection's way to the cache: answers go to the connection with this number.
pub(crate) struct IdbImages {
    pub(crate) conn: u64,
}

impl ImageStore for IdbImages {
    fn find(&mut self, lookup: u64, wanted: Vec<(String, u64)>) {
        let conn = self.conn;
        let answer = move |found: Images| {
            later(move || crate::web::with_driver(conn, move |d, now| d.found(lookup, found, now)));
        };
        with_db(move |db| {
            let Some(db) = db else { return answer(Vec::new()) };
            let store = db.transaction_with_str_and_mode(STORE, IdbTransactionMode::Readonly).and_then(|tx| Ok((tx.object_store(STORE)?, tx)));
            let Ok((store, tx)) = store else { return answer(Vec::new()) };
            let keys: Vec<String> = wanted.iter().map(|(key, _)| key.clone()).collect();
            let taken: Rc<RefCell<Option<Lookup>>> = Rc::new(RefCell::new(Some(Lookup::new(wanted))));
            for key in keys {
                let Ok(req) = store.get(&JsValue::from_str(&key)) else { continue };
                let (taken, r) = (taken.clone(), req.clone());
                let got = Closure::once_into_js(move || {
                    let Some(array) = result(&r).and_then(|v| v.dyn_into::<js_sys::Uint8Array>().ok()) else { return };
                    // Measured where it is, and copied into this program's memory only if the
                    // lookup takes it.
                    if let Some(lookup) = taken.borrow_mut().as_mut() {
                        lookup.offer(&key, u64::from(array.length()), || array.to_vec());
                    }
                });
                req.set_onsuccess(Some(got.unchecked_ref()));
            }
            // Once every lookup is done (or the transaction failed: with what was found by then).
            let finish = Rc::new(RefCell::new(Some(move || {
                if let Some(lookup) = taken.borrow_mut().take() {
                    answer(lookup.found());
                }
            })));
            // `error` can come once per failed lookup before the `abort`: these may run more than
            // once (each is left to the browser for the transaction's life).
            let ending = || {
                let finish = finish.clone();
                Closure::<dyn FnMut()>::new(move || {
                    if let Some(f) = finish.borrow_mut().take() {
                        f();
                    }
                })
                .into_js_value()
            };
            tx.set_oncomplete(Some(ending().unchecked_ref()));
            tx.set_onabort(Some(ending().unchecked_ref()));
            tx.set_onerror(Some(ending().unchecked_ref()));
        });
    }

    fn keep(&mut self, images: Images) {
        keep(images);
    }
}

fn result(req: &IdbRequest) -> Option<JsValue> {
    req.result().ok().filter(|v| !v.is_undefined())
}

/// Keep `images` (their bytes hash to their keys) for the next visit.
pub(crate) fn keep(images: Images) {
    if images.is_empty() {
        return;
    }
    with_db(move |db| {
        let Some(db) = db else { return };
        let Ok(tx) = db.transaction_with_str_and_mode(STORE, IdbTransactionMode::Readwrite) else { return };
        let Ok(store) = tx.object_store(STORE) else { return };
        let n = images.len();
        for (key, bytes) in images {
            let value = js_sys::Uint8Array::from(bytes.as_slice());
            if let Err(e) = store.put_with_key(&value, &JsValue::from_str(&key)) {
                log::warn!("live session: couldn't keep image {key}: {e:?}");
            }
        }
        let aborted = Closure::once_into_js(move || log::warn!("live session: the browser didn't keep {n} images (its storage may be full)"));
        tx.set_onabort(Some(aborted.unchecked_ref()));
    });
}
