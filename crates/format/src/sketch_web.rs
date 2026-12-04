//! Recognize Sketch archives in the browser without linking the desktop converter.

use crate::FormatError;
use figcraft_doc::Document;

pub use craft_sketch::{MIN_SKETCH, NEWEST_TESTED_VERSION, TOO_OLD, is_sketch};

/// Finds the installed face a PostScript name belongs to.
pub type FontLookup = Box<dyn Fn(&str) -> Option<(String, String)>>;

/// Recognize Sketch input and report the desktop requirement.
pub fn try_import(bytes: &[u8], name: &str) -> Option<Result<(Document, Vec<String>), FormatError>> {
    try_import_with_fonts(bytes, name, None)
}

/// Recognize Sketch input while retaining the native font-lookup API.
pub fn try_import_with_fonts(bytes: &[u8], name: &str, fonts: Option<FontLookup>) -> Option<Result<(Document, Vec<String>), FormatError>> {
    is_sketch(bytes).then(|| import_with_fonts(bytes, name, fonts))
}

/// Sketch imports require the desktop converter.
pub fn import(bytes: &[u8], name: &str) -> Result<(Document, Vec<String>), FormatError> {
    import_with_fonts(bytes, name, None)
}

/// Sketch imports require the desktop converter, regardless of available fonts.
pub fn import_with_fonts(_bytes: &[u8], _name: &str, _fonts: Option<FontLookup>) -> Result<(Document, Vec<String>), FormatError> {
    Err(FormatError::Corrupt("Sketch import requires the desktop app; save as .figcraft there to open the document in the browser".into()))
}
