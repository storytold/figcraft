//! Source-rendered, full-resolution image pixels for an exact adjustment tuple. These can
//! accompany an editable source image when another application supplies both representations.
use std::collections::BTreeMap;

use figcraft_doc::{
    ImageData,
    color::{ImageFilters, ImageRendition},
};

#[derive(Default)]
pub struct SourceRenditions {
    images: BTreeMap<String, BTreeMap<[u32; 7], (String, ImageData)>>,
}

impl SourceRenditions {
    pub fn filter_keys(&self) -> std::collections::BTreeSet<[u32; 7]> {
        self.images.values().flat_map(|variants| variants.keys().copied()).collect()
    }

    pub fn contains_source(&self, source_ref: &str) -> bool {
        self.images.contains_key(source_ref)
    }

    /// Insert an already decoded and validated still image. Conflicting pixels for the same
    /// source and settings cannot identify an authoritative rendition.
    pub fn insert(&mut self, source_ref: String, filters: ImageFilters, hash: String, data: ImageData) -> Result<(), &'static str> {
        let variants = self.images.entry(source_ref).or_default();
        let key = filters.key();
        if variants.get(&key).is_some_and(|(previous, _)| *previous != hash) {
            return Err("conflicting source image renditions for the same settings");
        }
        variants.insert(key, (hash, data));
        Ok(())
    }

    pub fn matching(&self, source_ref: &str, original: &str, size: (u32, u32), filters: ImageFilters) -> Option<(Box<ImageRendition>, ImageData)> {
        if filters.model.is_native() {
            return None;
        }
        let (hash, data) = self.images.get(source_ref)?.get(&filters.rendition_settings().with_inverted_tint().key())?;
        ((data.width, data.height) == size)
            .then(|| (Box::new(ImageRendition { original: original.to_owned(), image: hash.clone(), filters }), data.clone()))
    }
}
