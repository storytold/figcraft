//! Lazy image equality: images whose bytes can't be read are not equal to each other, and equal
//! content-hash keys compare equal without reading either store.

use std::io::Write;
use std::sync::Arc;

use crate::{ImageData, ImageLoader};

/// A store that holds nothing and counts its reads.
#[derive(Debug)]
struct Empty(u64, std::sync::atomic::AtomicU64);

impl ImageLoader for Empty {
    fn store_id(&self) -> u64 {
        self.0
    }
    fn load(&self, _: &str) -> Option<Arc<Vec<u8>>> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        None
    }
    fn stream_to(&self, _: &str, _: &mut dyn Write) -> std::io::Result<bool> {
        Ok(false)
    }
}

fn lazy(key: &str, store: &Arc<Empty>) -> ImageData {
    ImageData::lazy(key.into(), 4, 1, 1, Arc::clone(store) as Arc<dyn ImageLoader>)
}

#[test]
fn unreadable_lazy_images_are_not_equal() {
    let (a, b) = (Arc::new(Empty(1, 0.into())), Arc::new(Empty(2, 0.into())));
    assert_ne!(lazy("one", &a), lazy("two", &b));
}

#[test]
fn equal_content_hash_keys_compare_without_reading() {
    let (a, b) = (Arc::new(Empty(1, 0.into())), Arc::new(Empty(2, 0.into())));
    let key = "ab".repeat(32);
    assert_eq!(lazy(&key, &a), lazy(&key, &b));
    assert_eq!(a.1.load(std::sync::atomic::Ordering::Relaxed) + b.1.load(std::sync::atomic::Ordering::Relaxed), 0);
}
