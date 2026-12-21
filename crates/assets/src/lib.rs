//! Image payloads are independent of document operations. References are small, immutable and
//! checked by content, and the native cache keeps their encoded files out of undo snapshots.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Weak entries retain hashes while their immutable buffers are alive. The sweep threshold
/// grows with live data, so a large document never falls back to hashing on every paint.
#[derive(Default)]
struct ReferenceMemo {
    entries: std::collections::HashMap<usize, (std::sync::Weak<Vec<u8>>, AssetRef)>,
    sweep_at: usize,
}

impl ReferenceMemo {
    fn get(&self, bytes: &Arc<Vec<u8>>) -> Option<AssetRef> {
        let (old, reference) = self.entries.get(&(Arc::as_ptr(bytes) as usize))?;
        std::sync::Weak::ptr_eq(old, &Arc::downgrade(bytes)).then(|| reference.clone())
    }

    fn insert(&mut self, bytes: &Arc<Vec<u8>>, reference: AssetRef) {
        if self.entries.len() >= self.sweep_at.max(20_000) {
            self.entries.retain(|_, (data, _)| data.strong_count() > 0);
            self.sweep_at = self.entries.len().saturating_mul(2).max(20_000);
        }
        self.entries.insert(Arc::as_ptr(bytes) as usize, (Arc::downgrade(bytes), reference));
    }
}

pub mod cache;
pub mod preview;

/// The same per-image ceiling as native archive members, independent of document size.
pub const MAX_ASSET_BYTES: u64 = 512 << 20;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AssetRef {
    /// Local cache isolation. The guest derives it from the server and file, never trusts a
    /// scope supplied by a remote peer, and strips it from requests/uploads on the wire.
    pub scope: String,
    pub sha256: String,
    pub len: u64,
}

impl AssetRef {
    pub fn of_arc(bytes: &Arc<Vec<u8>>) -> Self {
        use std::sync::{Mutex, OnceLock, PoisonError};
        static MEMO: OnceLock<Mutex<ReferenceMemo>> = OnceLock::new();
        let memo = MEMO.get_or_init(Default::default);
        {
            let held = memo.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(reference) = held.get(bytes) {
                return reference;
            }
        }
        let reference = Self::of(bytes);
        let mut held = memo.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(bytes, reference.clone());
        reference
    }

    pub fn of(bytes: &[u8]) -> Self {
        Self { scope: String::new(), sha256: format!("{:x}", Sha256::digest(bytes)), len: bytes.len() as u64 }
    }

    pub fn valid(&self) -> bool {
        (self.scope.is_empty() || self.scope.len() == 64 && self.scope.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)))
            && self.len <= MAX_ASSET_BYTES
            && self.sha256.len() == 64
            && self.sha256.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    }

    pub fn verify(&self, bytes: &[u8]) -> bool {
        self.valid() && self.len == bytes.len() as u64 && Self::of(bytes).same_content(self)
    }

    pub fn same_content(&self, other: &Self) -> bool {
        self.sha256 == other.sha256 && self.len == other.len
    }

    pub fn cache_key(&self) -> String {
        if self.scope.is_empty() { self.sha256.clone() } else { Self::of(format!("{}:{}", self.scope, self.sha256).as_bytes()).sha256 }
    }
}

/// Local cache scope for a WebSocket endpoint and file. Normalize its implicit port and
/// trailing path slash exactly as a native invite does; tokens/queries never identify a file.
pub fn file_scope(server: &str, file: &str) -> String {
    let server = server.split('?').next().unwrap_or_default().trim();
    let (scheme, rest) = server.split_once("://").unwrap_or(("ws", server));
    let (host, path) = rest.find('/').map(|i| rest.split_at(i)).unwrap_or((rest, "/"));
    let port = if scheme.eq_ignore_ascii_case("wss") { "443" } else { "80" };
    let has_port = if host.starts_with('[') { host.rsplit_once(']').is_some_and(|(_, tail)| tail.starts_with(':')) } else { host.contains(':') };
    let host = if has_port { host.to_string() } else { format!("{host}:{port}") };
    let path = if path.ends_with('/') { path.to_string() } else { format!("{path}/") };
    AssetRef::of(format!("{}://{host}{path}\n{file}", scheme.to_ascii_lowercase()).as_bytes()).sha256
}

/// Serializes as raw binary bytes with postcard, without base64 or per-byte integer encoding.
/// Cloning an operation only clones this pointer, never its image payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blob(pub Arc<Vec<u8>>);

impl Serialize for Blob {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(&self.0)
    }
}

impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Bytes;
        impl<'de> serde::de::Visitor<'de> for Bytes {
            type Value = Blob;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("bounded image bytes")
            }
            fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Blob, E> {
                if v.len() as u64 > MAX_ASSET_BYTES {
                    return Err(E::custom("image exceeds the asset limit"));
                }
                Ok(Blob(Arc::new(v.to_vec())))
            }
            fn visit_byte_buf<E: serde::de::Error>(self, v: Vec<u8>) -> Result<Blob, E> {
                if v.len() as u64 > MAX_ASSET_BYTES {
                    return Err(E::custom("image exceeds the asset limit"));
                }
                Ok(Blob(Arc::new(v)))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Blob, A::Error> {
                use serde::de::Error;
                let mut bytes = Vec::new();
                while let Some(byte) = seq.next_element::<u8>()? {
                    if bytes.len() as u64 >= MAX_ASSET_BYTES {
                        return Err(A::Error::custom("image exceeds the asset limit"));
                    }
                    bytes.push(byte);
                }
                Ok(Blob(Arc::new(bytes)))
            }
        }
        d.deserialize_byte_buf(Bytes)
    }
}

thread_local! { static BLOCKING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
thread_local! {
    static PINNED: std::cell::RefCell<std::collections::BTreeMap<AssetRef, Arc<Vec<u8>>>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}
pub(crate) fn pinned(asset: &AssetRef) -> Option<Arc<Vec<u8>>> {
    PINNED.with_borrow(|images| images.get(asset).cloned())
}
/// Explicit export/rasterisation scope. Canvas resolution is nonblocking by default.
pub struct RequiredImages(bool, std::marker::PhantomData<std::rc::Rc<()>>);
impl Drop for RequiredImages {
    fn drop(&mut self) {
        if !self.0 {
            PINNED.with_borrow_mut(|images| images.clear());
        }
        BLOCKING.set(self.0);
    }
}
impl RequiredImages {
    pub fn retain(&self, asset: AssetRef) -> Result<(), String> {
        let bytes = cache::require(&asset)?;
        PINNED.with_borrow_mut(|images| images.insert(asset, bytes));
        Ok(())
    }
}
pub fn required_images() -> RequiredImages {
    RequiredImages(BLOCKING.replace(true), std::marker::PhantomData)
}

pub fn resolve(bytes: &Arc<Vec<u8>>, asset: Option<&AssetRef>) -> Option<Arc<Vec<u8>>> {
    if !bytes.is_empty() {
        return Some(bytes.clone());
    }
    let asset = asset?;
    resolve_reference(asset)
}

/// Resolve a network resource for paint without allocating an empty placeholder buffer.
pub fn resolve_reference(asset: &AssetRef) -> Option<Arc<Vec<u8>>> {
    if BLOCKING.get() { cache::require(asset).ok() } else { cache::display(asset) }
}

pub fn require(bytes: &Arc<Vec<u8>>, asset: Option<&AssetRef>) -> Result<Arc<Vec<u8>>, String> {
    match asset {
        _ if !bytes.is_empty() => Ok(bytes.clone()),
        Some(asset) => cache::require(asset),
        None => Ok(bytes.clone()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    #[test]
    fn export_holds_verified_bytes_until_the_outer_scope_ends() {
        let bytes = b"synthetic pinned original";
        let mut asset = AssetRef::of(bytes);
        asset.scope = file_scope("wss://pin.invalid", "synthetic");
        cache::store(&asset, bytes).unwrap();
        let outer = required_images();
        let inner = required_images();
        inner.retain(asset.clone()).unwrap();
        drop(inner);
        let held = pinned(&asset).unwrap();
        assert!(Arc::ptr_eq(&held, &cache::require(&asset).unwrap()));
        drop(outer);
        assert!(pinned(&asset).is_none());
    }
    #[test]
    fn resident_hashes_remain_memoized_past_twenty_thousand_live_buffers() {
        let mut memo = ReferenceMemo::default();
        let buffers: Vec<_> = (0..20_005u32).map(|i| Arc::new(i.to_le_bytes().to_vec())).collect();
        for bytes in &buffers {
            memo.insert(bytes, AssetRef::of(bytes));
        }
        for bytes in &buffers {
            assert_eq!(memo.get(bytes), Some(AssetRef::of(bytes)));
        }
        let weak = Arc::downgrade(&buffers[0]);
        drop(buffers);
        memo.sweep_at = 0;
        // Trigger a dead-entry sweep without relying on a global test cache.
        for i in 0..20_001u32 {
            let bytes = Arc::new(i.to_be_bytes().to_vec());
            memo.insert(&bytes, AssetRef::of(&bytes));
        }
        assert!(weak.upgrade().is_none());
        assert!(memo.entries.len() <= 20_000);
    }
    #[test]
    fn binary_assets_round_trip_without_base64_expansion() {
        let data = Blob(Arc::new(vec![255; 100_000]));
        let wire = postcard::to_allocvec(&data).unwrap();
        assert!(wire.len() < data.0.len() + 16);
        assert_eq!(postcard::from_bytes::<Blob>(&wire).unwrap(), data);
        let reference = AssetRef::of(&data.0);
        assert!(reference.verify(&data.0));
        assert!(!reference.verify(b"corrupt"));
        assert!(!AssetRef { scope: String::new(), sha256: "../escape".into(), len: 9 }.valid());
    }
}
