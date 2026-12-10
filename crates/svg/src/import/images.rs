//! One validation per distinct encoded raster. Several pattern or use elements can resolve
//! the same data URI as different allocations. The shared resolver still validates each new
//! image and enforces the drawing's aggregate work budget. No linked resource is read.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use craft_svg::tree::{self, usvg};

pub(super) struct Embedded {
    shared: tree::ImageResolver,
    oversized: Arc<AtomicUsize>,
}

impl Embedded {
    pub(super) fn new(limits: tree::Limits) -> Self {
        Self { shared: tree::ImageResolver::new(limits), oversized: Arc::default() }
    }

    pub(super) fn resolver(&self) -> usvg::ImageHrefResolver<'static> {
        let inner = self.shared.resolver();
        let oversized = Arc::clone(&self.oversized);
        let cache = Mutex::new(HashMap::new());
        let per_image = tree::Limits::default().embedded_raster_pixels;
        usvg::ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, options| {
                // Embedded SVG recurses through these same options and retains its separate
                // document/depth limits. Cache only raster images, never a nested document.
                let raster = matches!(mime, "image/png" | "image/jpg" | "image/jpeg" | "image/gif" | "image/webp")
                    || (mime == "text/plain"
                        && matches!(
                            craft_image_codecs::detect(&data),
                            Some(
                                craft_image_codecs::Format::Png
                                    | craft_image_codecs::Format::Jpeg
                                    | craft_image_codecs::Format::Gif
                                    | craft_image_codecs::Format::WebP
                            )
                        ));
                if !raster {
                    return (inner.resolve_data)(mime, data, options);
                }
                let key = (mime.to_owned(), Arc::clone(&data));
                let mut admitted = cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(image) = admitted.get(&key) {
                    return Some(usvg::ImageKind::clone(image));
                }
                if craft_image_codecs::probe_allocation_size(&data).is_ok_and(|(w, h)| u64::from(w) * u64::from(h) > per_image) {
                    oversized.fetch_add(1, Ordering::Relaxed);
                    return None;
                }
                let image = (inner.resolve_data)(mime, data, options)?;
                admitted.insert(key, image.clone());
                Some(image)
            }),
            resolve_string: inner.resolve_string,
        }
    }

    pub(super) fn report(&self, cx: &mut super::Ctx) {
        let usage = self.shared.usage();
        let limited = self.oversized.load(Ordering::Relaxed) + usage.raster_limit_images;
        if limited > 0 {
            cx.note(format!("{limited} embedded raster image references exceeded the SVG pixel budget and were left out"));
        }
        if usage.invalid_raster_images > 0 {
            cx.note(format!("{} embedded raster image references could not be decoded and were left out", usage.invalid_raster_images));
        }
    }
}
