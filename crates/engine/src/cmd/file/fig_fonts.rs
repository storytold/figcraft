//! The fonts an exported `.fig` file names for characters a text's own font lacks (#2524). Each
//! app picks its own stand-in for them, and a different one is a different width: lines break
//! elsewhere. Naming the font FigCraft drew them with keeps the layout.

use std::collections::BTreeSet;

use figcraft_doc::{Document, StyleRun, TextData};
use figcraft_text::FallbackSpan;

/// The fallback families whoever opens the file can be expected to have too: web fonts, not the
/// fonts that come with one operating system.
const SHARED_FALLBACKS: [&str; 24] = [
    "Inter",
    "BIZ UDPGothic",
    "Noto Sans",
    "Noto Sans JP",
    "Noto Sans KR",
    "Noto Sans SC",
    "Noto Sans Arabic",
    "Noto Sans Thai",
    "Noto Sans Lao",
    "Noto Sans Hebrew",
    "Noto Sans Devanagari",
    "Noto Sans Bengali",
    "Noto Sans Gurmukhi",
    "Noto Sans Gujarati",
    "Noto Sans Oriya",
    "Noto Sans Tamil",
    "Noto Sans Telugu",
    "Noto Sans Kannada",
    "Noto Sans Malayalam",
    "Noto Sans Georgian",
    "Noto Sans Symbols",
    "Noto Sans Symbols 2",
    "Noto Sans Symbols2",
    "Noto Sans Math",
];

/// `doc` with each text's fallback characters naming the font that draws them (`None` when no
/// layer changes), and what to tell the person about it.
pub(super) fn name_fallback_fonts(doc: &Document) -> (Option<Document>, Vec<String>) {
    let mut changed: Option<Document> = None;
    let mut written: BTreeSet<String> = BTreeSet::new();
    let mut elsewhere: BTreeSet<String> = BTreeSet::new();
    let mut kept_style = false;
    for n in doc.nodes() {
        let Some(text) = n.kind.text() else { continue };
        // A variable bound to the font decides it, whatever the layer says.
        if n.bound.contains_key("fontFamily") || n.bound.contains_key("fontStyle") {
            continue;
        }
        let (mut spans, other): (Vec<_>, Vec<_>) =
            figcraft_text::fallback_spans(text).into_iter().partition(|s| SHARED_FALLBACKS.contains(&s.family.as_str()));
        elsewhere.extend(other.into_iter().map(|s| s.family));
        // A new font on every character would take the layer off its text style.
        if n.styles.text.is_some() && spans.iter().map(|s| s.end - s.start).sum::<usize>() == text.char_count() && !spans.is_empty() {
            kept_style = true;
            continue;
        }
        if spans.is_empty() {
            continue;
        }
        let doc = changed.get_or_insert_with(|| doc.clone());
        if let Some(text) = doc.node_mut(n.id).and_then(|n| n.kind.text_mut()) {
            written.extend(spans.iter().map(|s| s.family.clone()));
            spans.sort_by_key(|s| s.start);
            set_fonts(text, &spans);
        }
    }
    let list = |names: BTreeSet<String>| names.into_iter().collect::<Vec<_>>().join(", ");
    let mut notes = Vec::new();
    if !written.is_empty() {
        notes.push(format!("characters a text's font lacks were written in {}, which draws them here", list(written)));
    }
    if !elsewhere.is_empty() {
        notes.push(format!(
            "some characters are drawn with {}, which may be missing where the file is opened: lines can break differently there",
            list(elsewhere)
        ));
    }
    if kept_style {
        notes.push("text wholly in a fallback font kept its text style's font: lines can break differently elsewhere".into());
    }
    (changed, notes)
}

/// Give the characters of each of `spans` (in text order, not overlapping) its font, in one pass
/// over the text's runs.
fn set_fonts(text: &mut TextData, spans: &[FallbackSpan]) {
    let mut runs = Vec::new();
    let mut next = spans.iter().peekable();
    for (start, end, style) in text.spans() {
        let mut at = start;
        while at < end {
            while next.peek().is_some_and(|f| f.end <= at) {
                next.next();
            }
            let (to, font) = match next.peek() {
                Some(f) if f.start <= at => (f.end.min(end), Some(*f)),
                Some(f) => (f.start.min(end), None),
                None => (end, None),
            };
            let mut style = style.clone();
            if let Some(font) = font {
                style.font_family.clone_from(&font.family);
                style.font_style.clone_from(&font.style);
                // The style link belongs to the font the characters leave.
                style.style_id = None;
            }
            runs.push(StyleRun { start: at, end: to, style });
            at = to;
        }
    }
    // One run over everything is the text's own style.
    if let [only] = runs.as_slice() {
        text.style = only.style.clone();
        runs.clear();
    }
    text.runs = runs;
    text.normalize();
}
