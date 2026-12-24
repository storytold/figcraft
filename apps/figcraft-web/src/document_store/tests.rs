//! The store against a real IndexedDB: run in a browser (`packaging/web/README.md`).

use figcraft_ui_egui::document_store::Conflict;
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

use super::*;

wasm_bindgen_test_configure!(run_in_browser);

pub(crate) async fn sleep(ms: i32) {
    let wait = js_sys::Promise::new(&mut |resolve, _| {
        web_sys::window().unwrap().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms).unwrap();
    });
    JsFuture::from(wait).await.unwrap();
}

/// What `store` answers to `ticket`; it must, though not at once.
async fn answer(store: &mut IndexedDbStore, ticket: Ticket) -> Answer {
    for _ in 0..500 {
        if let Some((_, answer)) = store.poll().into_iter().find(|(t, _)| *t == ticket) {
            return answer;
        }
        sleep(10).await;
    }
    panic!("the store never answered");
}

pub(crate) async fn load(store: &mut IndexedDbStore, key: &DocKey) -> Answer {
    let ticket = store.load(key);
    answer(store, ticket).await
}

pub(crate) async fn save(store: &mut IndexedDbStore, key: &DocKey, bytes: &[u8]) -> Answer {
    let ticket = store.save(key, "Poster", bytes.to_vec());
    answer(store, ticket).await
}

/// A store with a connection of its own, as another tab has.
pub(crate) fn tab() -> IndexedDbStore {
    IndexedDbStore::new(egui::Context::default())
}

fn key(key: &str) -> DocKey {
    DocKey::new(key).unwrap()
}

fn kept(bytes: &[u8]) -> Answer {
    Ok(StoreReply::Loaded(Some(bytes.to_vec())))
}

/// `record` under `key`, as another page of the origin writes one (undefined: nothing there).
pub(crate) async fn put_there(key: &DocKey, record: &JsValue) {
    let db = tab().0.database().await.unwrap();
    let transaction = documents(&db, web_sys::IdbTransactionMode::Readwrite).unwrap();
    let ended = committed(&transaction);
    let store = transaction.object_store(DOCUMENTS).unwrap();
    if record.is_undefined() { store.delete(&key.as_str().into()) } else { store.put_with_key(record, &key.as_str().into()) }.unwrap();
    ended.await.unwrap();
    db.close();
}

/// The database gone, then made by a page that only looked: version 1, without the documents' store.
/// That page's connection, which it closes for nobody.
async fn only_looked_at() -> web_sys::IdbDatabase {
    let factory = web_sys::window().unwrap().indexed_db().unwrap().unwrap();
    done(&factory.delete_database(DATABASE).unwrap()).await.unwrap();
    let db: web_sys::IdbDatabase = done(&factory.open(DATABASE).unwrap()).await.unwrap().dyn_into().unwrap();
    assert!(!db.object_store_names().contains(DOCUMENTS));
    db
}

#[wasm_bindgen_test]
async fn an_acknowledged_save_is_there_for_the_next_page() {
    let (mut page, key) = (tab(), key("acknowledged"));
    assert_eq!(load(&mut page, &key).await, Ok(StoreReply::Loaded(None)));
    for bytes in [b"one", b"two"] {
        assert_eq!(save(&mut page, &key, bytes).await, Ok(StoreReply::Saved));
        assert_eq!(load(&mut tab(), &key).await, kept(bytes));
    }
}

#[wasm_bindgen_test]
async fn a_save_over_another_tabs_is_refused_and_changes_nothing() {
    let (mut first, mut second, key) = (tab(), tab(), key("two tabs"));
    for tab in [&mut first, &mut second] {
        assert_eq!(load(tab, &key).await, Ok(StoreReply::Loaded(None)));
    }
    assert_eq!(save(&mut first, &key, b"first").await, Ok(StoreReply::Saved));
    assert_eq!(save(&mut second, &key, b"second").await, Err(StoreError::Conflict(Conflict::Changed)));
    assert_eq!(load(&mut tab(), &key).await, kept(b"first"));
    // Removed since: nothing comes back.
    put_there(&key, &JsValue::UNDEFINED).await;
    assert_eq!(save(&mut first, &key, b"first").await, Err(StoreError::Conflict(Conflict::Removed)));
    assert_eq!(load(&mut tab(), &key).await, Ok(StoreReply::Loaded(None)));
}

#[wasm_bindgen_test]
async fn a_record_without_a_file_is_damaged_and_one_without_a_stamp_is_not() {
    let (mut page, key) = (tab(), key("records"));
    let record = js_sys::Object::new();
    for bytes in [JsValue::UNDEFINED, "text".into()] {
        js_sys::Reflect::set(&record, &BYTES.into(), &bytes).unwrap();
        put_there(&key, &record).await;
        assert!(matches!(load(&mut page, &key).await, Err(StoreError::Corrupt(_))), "{bytes:?}");
    }
    js_sys::Reflect::set(&record, &BYTES.into(), &js_sys::Uint8Array::from(&b"theirs"[..]).buffer()).unwrap();
    put_there(&key, &record).await;
    assert_eq!(load(&mut page, &key).await, kept(b"theirs"));
    assert_eq!(save(&mut page, &key, b"ours").await, Ok(StoreReply::Saved));
    assert_eq!(load(&mut tab(), &key).await, kept(b"ours"));
}

#[wasm_bindgen_test]
async fn a_database_made_without_the_documents_store_gets_it() {
    only_looked_at().await.close();
    let (mut page, key) = (tab(), key("upgraded"));
    assert_eq!(load(&mut page, &key).await, Ok(StoreReply::Loaded(None)));
    assert_eq!(save(&mut page, &key, b"kept").await, Ok(StoreReply::Saved));
}

#[wasm_bindgen_test]
async fn an_upgrade_another_page_blocks_fails_and_works_once_that_is_gone() {
    let in_the_way = only_looked_at().await;
    let (mut page, key) = (tab(), key("blocked"));
    assert!(matches!(load(&mut page, &key).await, Err(StoreError::Unavailable(_))));
    in_the_way.close();
    assert_eq!(load(&mut page, &key).await, Ok(StoreReply::Loaded(None)));
    assert_eq!(save(&mut page, &key, b"kept").await, Ok(StoreReply::Saved));
}

#[wasm_bindgen_test]
async fn a_dead_connection_is_replaced_on_the_next_try() {
    let (mut page, key) = (tab(), key("dead connection"));
    assert_eq!(load(&mut page, &key).await, Ok(StoreReply::Loaded(None)));
    // Without the event that says so.
    page.0.db.borrow().as_ref().unwrap().close();
    assert!(matches!(save(&mut page, &key, b"kept").await, Err(StoreError::Io(_))));
    assert_eq!(save(&mut page, &key, b"kept").await, Ok(StoreReply::Saved));
}
