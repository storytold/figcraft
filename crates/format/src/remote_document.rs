//! Private recovery resource metadata, separate from ordinary portable native documents.
use crate::FormatError;
use figcraft_doc::ImageData;
use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub(crate) const MEMBER: &str = "remote-images.json";
pub(crate) const MAX_BYTES: u64 = 16 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RemoteImage {
    width: u32,
    height: u32,
    asset: figcraft_assets::AssetRef,
}

#[derive(Default, Serialize)]
pub(crate) struct Catalog(pub(crate) BTreeMap<String, RemoteImage>);

impl<'de> Deserialize<'de> for Catalog {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Entries;
        impl<'de> Visitor<'de> for Entries {
            type Value = Catalog;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("bounded recovery image references")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut entries = BTreeMap::new();
                while let Some(key) = map.next_key::<String>()? {
                    if entries.len() >= 20_000 || !ImageData::is_valid_key(&key) {
                        return Err(M::Error::custom("invalid recovery image index"));
                    }
                    let value: RemoteImage = map.next_value()?;
                    if !value.asset.valid()
                        || value.asset.len > ImageData::MAX_BYTES
                        || value.width > 65_535
                        || value.height > 65_535
                        || entries.contains_key(&key)
                    {
                        return Err(M::Error::custom("invalid recovery image reference"));
                    }
                    entries.insert(key, value);
                }
                Ok(Catalog(entries))
            }
        }
        d.deserialize_map(Entries)
    }
}

impl Catalog {
    pub(crate) fn collect<'a>(images: impl Iterator<Item = (&'a String, &'a ImageData)>) -> Result<Self, FormatError> {
        let mut out = Self::default();
        for (key, image) in images {
            let Some(asset) = image.remote_reference() else { continue };
            if let Some(previous) = out.0.get(key) {
                if previous.asset != asset {
                    return Err(FormatError::Io("conflicting recovery image identities".into()));
                }
                continue;
            }
            if out.0.len() >= 20_000 {
                return Err(FormatError::Io("too many recovery images".into()));
            }
            out.0.insert(key.clone(), RemoteImage { width: image.width, height: image.height, asset });
        }
        Ok(out)
    }
    pub(crate) fn restore(self, images: &mut BTreeMap<String, ImageData>) {
        for (key, value) in self.0 {
            images.entry(key).or_insert_with(|| ImageData::remote(value.asset, value.width, value.height));
        }
    }
}

/// Inspect legacy recovery keys only when their spelling (including JSON escapes) can occur.
/// Ordinary documents never acquire a network loader through this field.
pub(crate) fn legacy(text: &str) -> Result<Catalog, FormatError> {
    if !text.contains("remoteImageIndex") && !text.contains("\\u") {
        return Ok(Catalog::default());
    }
    #[derive(Deserialize)]
    struct Index {
        #[serde(default, rename = "remoteImageIndex")]
        remote: Catalog,
    }
    serde_json::from_str::<Index>(text).map(|index| index.remote).map_err(crate::io_err)
}
