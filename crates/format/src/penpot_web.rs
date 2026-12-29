//! Browser boundary for desktop-only Penpot conversion.

use crate::FormatError;
use figcraft_doc::Document;

/// Penpot imports require the desktop converter.
pub fn import(_bytes: &[u8]) -> Result<(Document, Vec<String>), FormatError> {
    Err(FormatError::Corrupt("Penpot import requires the desktop app; save as .figcraft there to open the document in the browser".into()))
}

/// Penpot exports require the desktop converter.
pub fn export(_doc: &Document) -> Result<(Vec<u8>, Vec<String>), FormatError> {
    Err(FormatError::Corrupt("Penpot export requires the desktop app; save as .figcraft and export from the desktop app".into()))
}
