//! What the page shows of a kept document: where saving it stands, in the window's top corner, what
//! to do when another tab changed it, and before it is open, why not.

use crate::controls::EditorUi as _;
use egui::{Align2, Area, Color32, Id, Order, RichText};

use super::{Conflict, Opening, SaveState, Trouble};
use crate::i18n::tr;
use crate::theme::{Tokens, regular, text_ink};

/// How far the save state's end is from the window's edge: it stands in the tab strip, clear of the
/// notifications and theme buttons there.
const CORNER_ROOM: f32 = 88.0;

fn state_text(state: SaveState) -> &'static str {
    match state {
        SaveState::Saved => tr("Saved"),
        SaveState::Saving => tr("Saving…"),
        SaveState::Failing(Trouble::Other) => tr("Not saved, retrying"),
        SaveState::Failing(Trouble::StorageFull) => tr("Not saved: the browser's storage is full"),
        SaveState::Failing(Trouble::TooLarge) => tr("Not saved: the document is over 512 MB"),
        SaveState::Failing(Trouble::TooMuchContent) => tr("Not saved: more images, versions or branches than can be opened again"),
        SaveState::Failing(Trouble::NewerVersion) => tr("Not saved: a newer version is in use. Reload the page to get it"),
        SaveState::Conflict(Conflict::Changed) => tr("Not saved: changed in another tab"),
        SaveState::Conflict(Conflict::Removed) => tr("Not saved: removed in another tab"),
    }
}

/// `state`'s colour, readable on the tab strip.
pub(super) fn state_ink(t: &Tokens, state: SaveState) -> Color32 {
    let ink = if matches!(state, SaveState::Saved | SaveState::Saving) { t.text_secondary } else { t.danger };
    text_ink(ink, t.tab_bar)
}

/// Show `state` in the tab strip's end. True when it was clicked, which only a conflict takes: the
/// click brings back its question ([`conflict_question`]) that was put aside.
pub fn save_state_badge(ctx: &egui::Context, state: SaveState, mirrored: bool) -> bool {
    let t = Tokens::get(ctx);
    let text = state_text(state);
    let asks = matches!(state, SaveState::Conflict(_));
    let (corner, x) = if mirrored { (Align2::LEFT_TOP, CORNER_ROOM) } else { (Align2::RIGHT_TOP, -CORNER_ROOM) };
    let shown =
        Area::new(Id::unique("figcraft_document_save_state")).order(Order::Middle).anchor(corner, [x, 0.0]).interactable(asks).show(ctx, |ui| {
            ui.set_height(crate::tabs::HEIGHT);
            ui.horizontal_centered(|ui| {
                if asks {
                    return crate::widgets::button(ui, text, false, true).clicked();
                }
                let shown = ui.caption(RichText::new(text).font(regular(12.0)).color(state_ink(&t, state)));
                crate::a11y::label(&shown, text);
                false
            })
            .inner
        });
    shown.inner
}

/// Says out loud that saving stopped working and that it works again, not each edit's save.
#[derive(Debug, Default)]
pub struct Announcer {
    trouble: Option<SaveState>,
}

impl Announcer {
    /// What to say as the state becomes `state`, if anything.
    pub fn next(&mut self, state: SaveState) -> Option<&'static str> {
        let trouble = match state {
            // Changes on their way tell nothing yet.
            SaveState::Saving => return None,
            SaveState::Saved => None,
            SaveState::Failing(_) | SaveState::Conflict(_) => Some(state),
        };
        (std::mem::replace(&mut self.trouble, trouble) != trouble).then(|| state_text(state))
    }
}

/// What to do about a document another tab changed or removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAnswer {
    /// Download this tab's document as a file.
    Download,
    /// Open the stored document in place of this tab's, whose changes go.
    Reload,
    /// Put the question aside.
    Later,
}

/// Ask what to do about a document another tab changed or removed. A removed one has no stored
/// version to load: this tab may hold the only copy.
pub fn conflict_question(ctx: &egui::Context, what: Conflict) -> Option<ConflictAnswer> {
    let t = Tokens::get(ctx);
    let (mut open, mut answer) = (true, None);
    let download = (tr("Download a copy"), ConflictAnswer::Download, true);
    let (title, text, choices) = match what {
        Conflict::Changed => (
            tr("Changed in another tab"),
            tr(
                "This document was changed in another tab, so this tab has stopped saving it. Nothing here is lost while this tab stays open. Download a copy to keep this tab's version, or load the stored one: changes made only in this tab are then lost.",
            ),
            vec![(tr("Load the stored version"), ConflictAnswer::Reload, false), download],
        ),
        Conflict::Removed => (
            tr("Removed in another tab"),
            tr(
                "This document was removed in another tab, so this tab has stopped saving it. This tab may have the only copy left. Download it before you close or reload the page.",
            ),
            vec![download],
        ),
    };
    crate::dialogs::window(title, ctx).order(Order::Foreground).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        crate::widgets::label(ui, text, t.text);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            for (label, choice, primary) in choices {
                let button = crate::widgets::button(ui, label, primary, true);
                if button.clicked() {
                    answer = Some(choice);
                } else if button.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(ConflictAnswer::Later);
                }
            }
        });
    });
    answer.or((!open).then_some(ConflictAnswer::Later))
}

/// What to tell the user when the stored version asked for ([`ConflictAnswer::Reload`]) couldn't open.
pub fn not_replaced_message() -> &'static str {
    tr("Couldn't load the stored version. This tab's version stays open.")
}

/// What to tell the user while the document isn't open.
pub fn opening_message(opening: Opening) -> &'static str {
    match opening {
        Opening::Reading => tr("Opening…"),
        Opening::Retrying => tr("The saved document can't be read right now. Trying again…"),
        Opening::Unreadable => tr("This document couldn't be opened. It may be damaged, or saved by a newer version. Nothing was changed."),
        Opening::TooLarge => tr("This document is too large to open in the browser (over 512 MB). Nothing was changed."),
        Opening::Incomplete => tr(
            "This document can't be opened in full here: some of its layers, images, versions or branches couldn't be read. It stays closed, as saving it would lose them. Nothing was changed.",
        ),
        Opening::NewerVersion => tr("A newer version of FigCraft keeps the documents here. Reload the page to get it. Nothing was changed."),
    }
}

/// Where the last changes of a page's document are once the page stopped on an internal error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastChanges {
    /// In the store or in the page's recovery copies, or there were none.
    Kept,
    /// Only on their way to the store.
    Saving,
    /// Nowhere: the save failed or couldn't begin, and there was no room for a copy.
    Lost,
}

/// What a page with a document of its own says once it stopped: `unsaved` files had unsaved changes,
/// the document among them, and `kept` of them come back (`None`: not one). It asks for a reload only
/// when that loses nothing the browser may still keep.
pub fn stopped_message(changes: LastChanges, unsaved: usize, kept: Option<usize>) -> String {
    let next = match (changes, kept) {
        (LastChanges::Kept, _) => return crate::browser_stopped(unsaved, Some(kept.unwrap_or_default())),
        (LastChanges::Saving, _) => tr("This document's last changes are still being saved. Keep this page open until this message changes."),
        (LastChanges::Lost, Some(_)) => tr(
            "This document's last changes couldn't be saved. The other unsaved files the browser had room for are kept, and open again with this page.",
        ),
        (LastChanges::Lost, None) if unsaved > 1 => tr("Neither this document's last changes nor the other unsaved files could be saved."),
        (LastChanges::Lost, None) => tr("This document's last changes couldn't be saved."),
    };
    format!("{} {next}", tr("FigCraft stopped because of an internal error."))
}
