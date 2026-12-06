use super::tree::{item, separator};
use super::{FigApp, Tokens, Ui, json, tr};

/// The context menu's entries for the misspelled word it was opened on at `pos` while editing
/// text: its suggestions (or a disabled "No suggestions"), then Ignore and Add to dictionary.
/// Returns whether one was picked.
pub(super) fn spelling_entries(app: &mut FigApp, ui: &mut Ui, pos: egui::Pos2, t: &Tokens) -> bool {
    let Some((_, index, word, suggestions)) = app.ui.context_spelling.clone().filter(|c| c.0 == pos) else { return false };
    let mut picked = None;
    if suggestions.is_empty() {
        item(ui, tr("No suggestions"), "", false, false, t);
    }
    for s in &suggestions {
        if item(ui, s, "", true, false, t) {
            picked = Some(("text.replaceWord", json!({"index": index, "with": s})));
        }
    }
    separator(ui);
    if item(ui, tr("Ignore"), "", true, false, t) {
        picked = Some(("text.ignoreWord", json!({"word": word})));
    }
    if item(ui, tr("Add to dictionary"), "", true, false, t) {
        picked = Some(("text.addWord", json!({"word": word})));
    }
    separator(ui);
    picked.map(|(id, p)| app.run(id, p)).is_some()
}
