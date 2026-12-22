//! What the page shows of a kept document: where saving it stands, in the window's top corner, what
//! to do when another tab changed it, and before it is open, why not.

use egui::{Align2, Area, Color32, Id, Order, RichText};

use super::{Opening, SaveState, Trouble};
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
        SaveState::Failing(Trouble::NewerVersion) => tr("Not saved: a newer version is in use. Reload the page to get it"),
        SaveState::Conflict => tr("Not saved: changed in another tab"),
    }
}

/// `state`'s colour, readable on the tab strip.
pub(super) fn state_ink(t: &Tokens, state: SaveState) -> Color32 {
    let ink = if matches!(state, SaveState::Saved | SaveState::Saving) { t.text_secondary } else { t.danger };
    text_ink(ink, t.tab_bar)
}

/// Show `state` in the tab strip's end. True when it was clicked, which only a conflict takes: its
/// question ([`conflict_question`]) was put aside.
pub fn save_state_badge(ctx: &egui::Context, state: SaveState, mirrored: bool) -> bool {
    let t = Tokens::get(ctx);
    let text = state_text(state);
    let asks = state == SaveState::Conflict;
    let (corner, x) = if mirrored { (Align2::LEFT_TOP, CORNER_ROOM) } else { (Align2::RIGHT_TOP, -CORNER_ROOM) };
    let shown =
        Area::new(Id::unique("figcraft_document_save_state")).order(Order::Middle).anchor(corner, [x, 0.0]).interactable(asks).show(ctx, |ui| {
            ui.set_height(crate::tabs::HEIGHT);
            ui.horizontal_centered(|ui| {
                if asks {
                    return crate::widgets::button(ui, text, false, true).clicked();
                }
                let shown = ui.label(RichText::new(text).font(regular(12.0)).color(state_ink(&t, state)));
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
            SaveState::Failing(_) | SaveState::Conflict => Some(state),
        };
        (std::mem::replace(&mut self.trouble, trouble) != trouble).then(|| state_text(state))
    }
}

/// What to do about a document another tab changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictAnswer {
    /// Download this tab's document as a file.
    Download,
    /// Load the page again with the stored document: this tab's changes go.
    Reload,
    /// Put the question aside.
    Later,
}

/// Ask what to do about a document another tab changed. It doesn't take the keyboard from what is
/// being typed.
pub fn conflict_question(ctx: &egui::Context) -> Option<ConflictAnswer> {
    let t = Tokens::get(ctx);
    let (mut open, mut answer) = (true, None);
    crate::dialogs::window(tr("Changed in another tab"), ctx).order(Order::Foreground).open(&mut open).show(ctx, |ui| {
        ui.set_width(380.0);
        crate::widgets::label(
            ui,
            tr("This document was changed or removed in another tab, so this tab has stopped saving it. Nothing here is lost while this tab stays open. Download a copy to keep this tab's version, or load the stored one: changes made only in this tab are then lost."),
            t.text,
        );
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            for (label, choice, primary) in
                [(tr("Load the stored version"), ConflictAnswer::Reload, false), (tr("Download a copy"), ConflictAnswer::Download, true)]
            {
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

/// What to tell the user while the document isn't open.
pub fn opening_message(opening: Opening) -> &'static str {
    match opening {
        Opening::Reading => tr("Opening…"),
        Opening::Retrying => tr("The saved document can't be read right now. Trying again…"),
        Opening::Unreadable => tr("This document couldn't be opened. It may be damaged, or saved by a newer version. Nothing was changed."),
        Opening::TooLarge => tr("This document is too large to open in the browser (over 512 MB). Nothing was changed."),
        Opening::NewerVersion => tr("A newer version of FigCraft keeps the documents here. Reload the page to get it. Nothing was changed."),
    }
}
