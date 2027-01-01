//! Notifications: every message the app showed at the bottom of the window, kept for the session
//! so one missed while it showed can be read again (#2946). A bell in the tab bar, beside the
//! theme toggle, carries a dot while some are unread and opens the list; closing the list marks
//! them read.

use crate::controls::EditorUi as _;
use std::collections::VecDeque;

use egui::{Rect, Sense, Ui, Vec2, pos2, vec2};
use serde_json::{Value, json};

use crate::a11y;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::popover::{Hold, Open, Popover};
use crate::theme::{Tokens, regular};
use crate::{FigApp, widgets};

/// The oldest messages go past this many.
const KEEP: usize = 200;
const WIDTH: f32 = 320.0;
const LIST_HEIGHT: f32 = 360.0;

/// The bell's widget id.
pub(crate) fn bell_id() -> egui::Id {
    egui::Id::unique("notices_bell")
}

/// The list's egui area.
fn list_id() -> egui::Id {
    egui::Id::unique("notices")
}

/// One message and when it was shown (Unix seconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub text: String,
    /// The engine's English when `text` is its translation (an engine refusal): what the control
    /// channel reports, the same on every machine.
    pub english: Option<String>,
    pub at: u64,
    pub read: bool,
}

/// The session's messages, oldest first, and the list while it is open.
#[derive(Default)]
pub struct Notices {
    list: VecDeque<Notice>,
    pop: Option<Popover>,
}

impl Notices {
    /// Keep `text`, shown at `at`. The same message again (a retry, a repeated click) moves its
    /// entry to the top instead of filling the list with copies.
    pub fn push(&mut self, text: &str, at: u64) {
        self.push_translated(text, None, at);
    }

    /// [`push`](Self::push) for an engine message shown translated, `english` its engine text.
    /// The same message is matched by its engine English, so one shown again in another language
    /// still moves its entry.
    pub fn push_translated(&mut self, text: &str, english: Option<&str>, at: u64) {
        let same = english.unwrap_or(text);
        if let Some(i) = self.list.iter().position(|n| n.english.as_deref().unwrap_or(&n.text) == same) {
            self.list.remove(i);
        } else if self.list.len() == KEEP {
            self.list.pop_front();
        }
        self.list.push_back(Notice { text: text.to_owned(), english: english.map(str::to_owned), at, read: false });
    }

    pub fn unread(&self) -> usize {
        self.list.iter().filter(|n| !n.read).count()
    }

    pub fn is_open(&self) -> bool {
        self.pop.is_some()
    }

    /// Open or close the list; closing it (also when it was closed) marks every message read.
    pub fn set_open(&mut self, open: bool) {
        if !open {
            self.pop = None;
            self.list.iter_mut().for_each(|n| n.read = true);
        } else if self.pop.is_none() {
            self.pop = Some(Popover::with_id(list_id(), tr("Notifications")).width(WIDTH).pad(12.0));
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    /// The control channel's view (`ui.inspect` → `notices`), newest first: engine messages in the
    /// engine's English, whatever the UI language.
    pub fn inspect(&self) -> Value {
        let text = |n: &Notice| n.english.clone().unwrap_or_else(|| n.text.clone());
        let items: Vec<_> = self.list.iter().rev().map(|n| json!({"text": text(n), "at": n.at, "read": n.read})).collect();
        json!({"open": self.is_open(), "unread": self.unread(), "items": items})
    }
}

/// The bell, its centre at `center`, and the list it opens; returns the bell's rect.
pub fn bell(app: &mut FigApp, ui: &mut Ui, t: &Tokens, center: egui::Pos2, size: f32, icon: f32) -> Rect {
    let r = Rect::from_center_size(center, Vec2::splat(size));
    let unread = app.ui.notices.unread();
    let tip = if unread == 0 { tr("Notifications").to_owned() } else { trf("Notifications, {n} unread", &[("n", &unread)]) };
    let resp = ui.interact(r, bell_id(), Sense::click()).on_hover_text(tip.as_str());
    if resp.hovered() || app.ui.notices.is_open() {
        ui.painter().rect_filled(r, egui::CornerRadius::same(5), t.hover);
    }
    let glyph = Rect::from_center_size(r.center(), Vec2::splat(icon));
    icons::paint(ui.painter(), glyph, Icon::Bell, t.icon);
    if unread > 0 {
        ui.painter().circle(glyph.right_top() + vec2(-2.0, 3.0), 3.5, crate::theme::accent_over(t, t.tab_bar), egui::Stroke::new(1.5, t.tab_bar));
    }
    if resp.clicked() {
        let open = !app.ui.notices.is_open();
        app.ui.notices.set_open(open);
    }
    a11y::menu_button(&resp, &tip, app.ui.notices.is_open());
    if app.ui.notices.is_open() {
        // A keyboard user who opened the list moves into it, and back to the bell when it closes.
        a11y::popup(&mut app.ui.nav, resp.id, list_id());
    }
    list(app, ui.ctx(), t, r);
    r
}

/// The open list under the bell at `anchor`.
fn list(app: &mut FigApp, ctx: &egui::Context, t: &Tokens, anchor: Rect) {
    let Some(mut pop) = app.ui.notices.pop.take() else { return };
    let at = pos2((anchor.max.x - WIDTH).max(8.0), anchor.max.y + 4.0);
    let notices = &mut app.ui.notices;
    let mut clear = false;
    let mut copy = None;
    let close = pop.show(ctx, Open::At(at), Hold { rects: &[anchor], escape: false }, |ui| {
        if notices.list.is_empty() {
            ui.caption(egui::RichText::new(tr("No notifications")).color(t.text_secondary));
            return;
        }
        egui::ScrollArea::vertical().max_height(LIST_HEIGHT).auto_shrink([false, true]).show(ui, |ui| {
            for (i, n) in notices.list.iter().enumerate().rev() {
                if row(ui, t, i, n) {
                    copy = Some(n.text.clone());
                }
            }
        });
        ui.add_space(8.0);
        clear = widgets::button(ui, tr("Clear all"), false, true).clicked();
    });
    notices.pop = Some(pop);
    if let Some(text) = copy {
        // Through the app, which keeps an injected (control channel) click off the system clipboard.
        app.clipboard_set_text(&text);
    }
    let notices = &mut app.ui.notices;
    if clear {
        notices.clear();
    }
    if close {
        notices.set_open(false);
    }
}

/// A message: a dot while unread, its text (selectable), when it showed, and a Copy link; true
/// when Copy was clicked.
fn row(ui: &mut Ui, t: &Tokens, i: usize, n: &Notice) -> bool {
    let mut copy = false;
    ui.push_id(i, |ui| {
        ui.horizontal_top(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
            if !n.read {
                ui.painter().circle_filled(dot.center(), 3.0, crate::theme::accent_over(t, t.panel));
            }
            ui.vertical(|ui| {
                ui.set_width(WIDTH - 2.0 * 12.0 - 8.0 - 12.0);
                // Keep the wrapped message and its Copy link in one newest-first row.
                ui.add(egui::Label::new(egui::RichText::new(&n.text).font(regular(12.0)).color(t.text)).selectable(true).wrap());
                ui.horizontal(|ui| {
                    ui.caption(egui::RichText::new(crate::canvas::comments::ago_long(n.at)).font(regular(11.0)).color(t.text_secondary));
                    copy = ui.link(egui::RichText::new(tr("Copy")).font(regular(11.0))).clicked();
                });
            });
        });
        ui.add_space(6.0);
    });
    copy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeat_moves_the_newest_and_the_oldest_go_past_the_limit() {
        let mut n = Notices::default();
        n.push("a", 1);
        n.set_open(true);
        n.set_open(false);
        n.push("b", 2);
        n.push("a", 3);
        assert_eq!(n.list.len(), 2, "the same message again is one entry");
        assert_eq!(n.list.back().map(|x| x.text.as_str()), Some("a"), "and it moves to the top");
        assert_eq!(n.unread(), 2, "shown again, it is unread again");
        for i in 0..KEEP + 5 {
            n.push(&i.to_string(), 3);
        }
        assert!(n.list.len() <= KEEP);
        assert!(n.list.iter().all(|x| x.text != "a"), "the oldest went first");
    }

    /// A window in Russian shows its messages in Russian; the notifications and the last error the
    /// control channel reads keep their English, with counts and names filled in.
    #[test]
    fn translated_messages_keep_their_english_for_the_control_channel() {
        let _ru = crate::i18n::scoped_test_language("ru");
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        app.toast_tr(|| crate::i18n::trn("Folder deleted; its {n} files are kept", 2, &[]));
        let shown = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert_eq!(shown, "Папка удалена; её 2 файла сохранены");
        assert_eq!(app.ui.notices.inspect()["items"][0]["text"], "Folder deleted; its 2 files are kept");

        assert!(crate::widgets::style_picker::paste_style(&mut app, &format!("{}not a style", crate::widgets::style_picker::STYLE_CLIP)));
        let shown = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert_eq!(shown, "Не удалось прочитать скопированный стиль.");
        assert_eq!(app.ui.last_error.as_deref(), Some("Could not read the copied style."));
        assert_eq!(app.ui.notices.inspect()["items"][0]["text"], "Could not read the copied style.");

        // A style that pastes: its step in the undo history, which `document.inspect` reports.
        let style = json!({"id": "1", "name": "Photo", "type": "effect", "effects": [figcraft_doc::Effect::of_type("layerBlur")]});
        assert!(crate::widgets::style_picker::paste_style(&mut app, &format!("{}{style}", crate::widgets::style_picker::STYLE_CLIP)));
        assert_eq!(app.session.undo_labels(1), ["Paste style"]);

        // A readable style whose image isn't: the import's error, not the payload's.
        let paint = figcraft_color::Paint::image("lost", figcraft_color::ImageScaleMode::Fill);
        let style = json!({"id": "1", "name": "Photo", "type": "paint", "paints": [paint], "images": {"lost": "not base64!"}});
        app.ui.last_error = None;
        app.ui.toast = None;
        assert!(crate::widgets::style_picker::paste_style(&mut app, &format!("{}{style}", crate::widgets::style_picker::STYLE_CLIP)));
        let shown = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
        assert_eq!(shown, "Не удалось прочитать скопированный стиль.");
        assert_eq!(app.ui.last_error.as_deref(), Some("Could not read the copied style."));
        assert_eq!(app.ui.notices.inspect()["items"][0]["text"], "Could not read the copied style.");
    }

    /// Every toggle that says which way it went, and the count of layers a command left alone.
    #[test]
    fn command_notes_keep_their_english_for_the_control_channel() {
        let _ru = crate::i18n::scoped_test_language("ru");
        let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(crate::NoServices));
        for (id, on, off) in crate::app::TOGGLE_NOTES {
            for (state, english) in [(true, on), (false, off)] {
                app.note_toggle(id, &json!({"on": state}));
                let shown = app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
                assert_eq!(shown, crate::i18n::tr(english));
                assert_ne!(shown, *english, "{id} reads in Russian");
                assert_eq!(app.ui.notices.inspect()["items"][0]["text"], *english);
            }
        }
        app.note_skipped("text.calculate", &json!({"skipped": [1, 2]}));
        assert_eq!(app.ui.notices.inspect()["items"][0]["text"], "2 text layers aren't math and stayed as they were");
    }
}
