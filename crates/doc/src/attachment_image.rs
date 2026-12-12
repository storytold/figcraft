//! Image checks shared by comment authors and session servers.

use craft_image_codecs::{DecodeOptions, DecodeWarning, Format, Image, Limits};

/// Decode the complete attachment within the live image limits. The ordinary image
/// renderer may display recovered pixels, but a posted attachment must be intact.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    crate::attachment_gif::validate_gif(bytes)?;
    let format = craft_image_codecs::detect(bytes);
    if format == Some(Format::Png) {
        // The pixel decoder can recover a frame before it checks the trailing chunks.
        let mut strict = png::DecodeOptions::default();
        strict.set_ignore_checksums(false);
        strict.set_skip_ancillary_crc_failures(false);
        png::Decoder::new_with_options(std::io::Cursor::new(bytes), strict)
            .read_info()
            .and_then(|mut reader| reader.finish())
            .map_err(|e| format!("damaged PNG: {e}"))?;
    }
    let keep_orientation = !matches!(format, Some(Format::Heif | Format::Avif));
    let options = DecodeOptions { keep_orientation, limits: Limits::new(65_535, 65_535, u64::MAX, 512 << 20) };
    let image = craft_image_codecs::decode_with(bytes, &options).map_err(|e| format!("unreadable image: {e}"))?;
    if let Some(warning) = image.warnings.iter().find(|w| matches!(w, DecodeWarning::Truncated { .. })) {
        return Err(warning.to_string());
    }
    Ok(image)
}

/// Less-common codecs omitted from the browser package; desktop keeps the full codec set.
pub fn desktop_image_format(bytes: &[u8]) -> Option<craft_image_codecs::Format> {
    craft_image_codecs::detect(bytes).filter(|format| {
        matches!(
            format,
            Format::Dds
                | Format::Dicom
                | Format::Dpx
                | Format::Cineon
                | Format::OpenExr
                | Format::Fits
                | Format::Iff
                | Format::Jp2
                | Format::JpegLs
                | Format::Pnm
                | Format::Tga
                | Format::Tiff
                | Format::Xpm
                | Format::Heif
                | Format::Avif
        )
    })
}
