//! The fonts a file records (#1025, [`figcraft_doc::font_record`]): saving writes, for each family
//! and style the text is set in, the face this computer draws it in (PostScript name and version)
//! and the font store source it downloads from. A font this computer doesn't have keeps what the
//! file recorded, so saving on a computer without it doesn't lose that. [`used`] compares the file's
//! record with the fonts here: the same face, another version of it, or none.

use std::collections::BTreeMap;

use figcraft_doc::{Document, FontRecord};
use figcraft_text::FaceIdentity;
use serde_json::{Value, json};

use super::{each_font, source};
use crate::{Result, Session};

/// How the face this computer draws a font in compares with the one the file recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontMatch {
    /// The same PostScript name and version (each that the file recorded).
    Exact,
    /// Another version or face of that family and style, or one that can't be told to be the
    /// recorded one (the face here lacks a name or version the file recorded).
    OtherVersion,
    /// Here, but the file recorded nothing to compare it with (saved before fonts were recorded,
    /// or on a computer without the font).
    Installed,
    /// Not here in that style: its text draws in a near style or a fallback font.
    Missing,
}

impl FontMatch {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::OtherVersion => "otherVersion",
            Self::Installed => "installed",
            Self::Missing => "missing",
        }
    }
}

/// A family and style the document's text uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedFont {
    /// What the file recorded for it when it was opened (only its names when nothing was).
    pub recorded: FontRecord,
    /// The face this computer has in that very style.
    pub here: Option<FaceIdentity>,
}

impl UsedFont {
    pub fn matches(&self) -> FontMatch {
        let Some(here) = &self.here else { return FontMatch::Missing };
        let r = &self.recorded;
        if r.postscript.is_none() && r.version.is_none() {
            return FontMatch::Installed;
        }
        // A recorded field the face here can't confirm counts as a difference.
        let differs = |recorded: &Option<String>, here: &Option<String>| recorded.is_some() && recorded != here;
        if differs(&r.postscript, &here.postscript) || differs(&r.version, &here.version) { FontMatch::OtherVersion } else { FontMatch::Exact }
    }

    /// What saving the file records for it now: the face here, else what the file had.
    fn saved(self) -> FontRecord {
        let Self { mut recorded, here } = self;
        if let Some(here) = here {
            recorded.postscript = here.postscript;
            recorded.version = here.version;
        }
        recorded.source = source(&recorded.family).or(recorded.source);
        recorded
    }
}

/// Each family and style the text of `doc` (its layers, styled ranges and text styles) is set in,
/// once (names compare ignoring case), sorted.
pub fn used(doc: &Document) -> Vec<UsedFont> {
    used_all(doc).0
}

/// [`used`], and whether that is every one: false when a layer or text style is bound to font
/// variables in more mode combinations than are tried, so some fonts it uses may be absent.
fn used_all(doc: &Document) -> (Vec<UsedFont>, bool) {
    let mut named: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
    let complete = each_font(doc, |family, style, _| {
        if let Some(style) = style {
            named.entry((family.to_lowercase(), style.to_lowercase())).or_insert_with(|| (family.to_string(), style.to_string()));
        }
    });
    let used = named
        .into_values()
        .map(|(family, style)| {
            let before = doc.fonts.iter().find(|r| r.is(&family, &style)).cloned().unwrap_or_default();
            let here = figcraft_text::face_identity(&family, &style);
            UsedFont { recorded: FontRecord { family, style, ..before }, here }
        })
        .collect();
    (used, complete)
}

/// Sets what `doc` (a copy being saved) records of its fonts ([`UsedFont::saved`]); fonts no text
/// uses any more are dropped, unless not every font could be told ([`used_all`]): then the file's
/// other records are kept, as they may still be used.
pub fn record(doc: &mut Document) {
    let (used, complete) = used_all(doc);
    let mut fonts: Vec<FontRecord> = used.into_iter().map(UsedFont::saved).collect();
    if !complete {
        let kept: Vec<FontRecord> = doc.fonts.iter().filter(|r| !fonts.iter().any(|f| f.is(&r.family, &r.style))).cloned().collect();
        fonts.extend(kept);
    }
    doc.fonts = fonts;
}

/// `text.usedFonts`.
pub(super) fn used_fonts(s: &mut Session, _: &Value) -> Result<Value> {
    let (used, complete) = used_all(s.doc()?);
    let fonts: Vec<Value> = used
        .into_iter()
        .map(|u| {
            let r = &u.recorded;
            json!({
                "family": r.family,
                "style": r.style,
                "recorded": {"postscript": r.postscript, "version": r.version, "source": r.source},
                "here": u.here.as_ref().map(|h| json!({"postscript": h.postscript, "version": h.version})),
                "match": u.matches().name(),
            })
        })
        .collect();
    Ok(json!({ "fonts": fonts, "complete": complete }))
}
