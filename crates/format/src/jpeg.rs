//! A JPEG header check run before any JPEG from a file is decoded: on the canvas and in exports
//! (`figcraft-render`) and for the pictures files carry ([`crate::thumbnail`]).

pub use craft_jpeg::finer_than_first;

/// Keep rejecting the malformed RGB sampling patterns from #1490, but allow progressive
/// four-component images with a finer black plane through the updated decoder (#1492).
pub fn unsupported_sampling(bytes: &[u8]) -> bool {
    finer_than_first(bytes) && !craft_image_codecs::jpeg_info(bytes).is_some_and(|info| info.layout == craft_image_codecs::ChannelLayout::Cmyk)
}
