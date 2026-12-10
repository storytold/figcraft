//! What a file records about each font its text is set in (#1025): text names a font only by
//! family and style, so the file also keeps the face it was last saved with (its PostScript name
//! and version) and where it can be downloaded. Another computer can then tell whether the font it
//! has is the same one or another version of it, and fetch a missing one from the right place.

use serde::{Deserialize, Serialize};

/// One family and style the document's text uses, as it was when the file was last saved.
/// Everything but the names is unknown (`None`) for a font the saving computer didn't have.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct FontRecord {
    /// As the text names it.
    pub family: String,
    pub style: String,
    /// The face's PostScript name ("Inter-SemiBold").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postscript: Option<String>,
    /// The face's version string ("Version 4.001").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// The font store source it can be downloaded from ("Google Fonts", "Noto").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl FontRecord {
    /// A record of `family` and `style` that knows nothing else.
    pub fn named(family: impl Into<String>, style: impl Into<String>) -> Self {
        Self { family: family.into(), style: style.into(), ..Self::default() }
    }

    /// Whether this records `family` and `style` (names compare ignoring outer spaces and case, in
    /// any script, as the fonts a document uses are told apart).
    pub fn is(&self, family: &str, style: &str) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        same(&self.family, family) && same(&self.style, style)
    }
}
