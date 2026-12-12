//! The @mention picker while typing in board text: an `@` typed in a sticky, shape, text, mind map
//! node or connector label offers the people `board.people` lists (as the comment composer's picker
//! does); the arrows choose, Enter or Tab or a click puts the mention in (`board.mention`), Escape
//! dismisses it for that `@`.

use egui::{Context, Id, Key, Modifiers, Sense, vec2};
use figcraft_doc::NodeId;
use serde_json::json;

use crate::FigApp;
use crate::comments::{mention_matches, mention_rows, popover_frame};
use crate::theme::Tokens;

/// What `board.people` was read for: the document (uid), its revision and a hash of who is in the
/// live session under which name.
type PeopleKey = (u64, u64, u64);

/// Where an `@` is typed: the document (uid), the editing session, the text layer and the `@`'s
/// char index.
type At = (u64, u64, NodeId, usize);

/// The picker: what it offers now, and an `@` dismissed with Escape.
#[derive(Clone, Debug, Default)]
pub struct BoardMentionPick {
    /// The `@` names are offered for.
    at: Option<At>,
    names: Vec<String>,
    pub sel: usize,
    /// The `@` dismissed with Escape, while it is still the one being typed after.
    dismissed: Option<At>,
    /// `board.people` and your name, as last read.
    people: Option<(PeopleKey, Vec<String>, String)>,
}

impl BoardMentionPick {
    /// It offers names.
    pub fn active(&self) -> bool {
        self.at.is_some() && !self.names.is_empty()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// The `@query` before the caret of the board text being typed in: where the `@` is and what
/// follows it. An `@` that already starts a mention starts none.
fn query(app: &FigApp) -> Option<(At, String)> {
    let ds = app.session.ds().ok()?;
    if !figcraft_engine::board::is_board(&ds.doc) {
        return None;
    }
    let te = ds.text_edit.as_ref().filter(|te| te.caret == te.anchor && te.preedit.is_none())?;
    if figcraft_engine::board::is_code_text(&ds.doc, te.id) {
        return None;
    }
    let td = ds.doc.node(te.id)?.kind.text()?;
    let (a, b) = figcraft_doc::mention_query(&td.characters, te.caret)?;
    let at = td.characters.get(..a)?.chars().count();
    if td.style_at(at).mention.is_some() {
        return None;
    }
    Some(((ds.uid, te.editing_session, te.id, at), td.characters.get(a + 1..b)?.to_string()))
}

/// Who is in the live session under which name, as a hash (a rename changes it).
fn roster(app: &FigApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (id, p) in &app.session.live().peers {
        (id, &p.name).hash(&mut h);
    }
    h.finish()
}

/// Bring the picker up to date with the edit.
fn update(app: &mut FigApp) {
    let found = query(app);
    // A dismissal lasts while its `@` is the one typed after: once it is gone, a new `@` there offers
    // names again.
    let pick = &mut app.ui.board_mention;
    if pick.dismissed.is_some() && found.as_ref().map(|f| f.0) != pick.dismissed {
        pick.dismissed = None;
    }
    let found = found.filter(|(at, _)| pick.dismissed != Some(*at));
    let names = match &found {
        Some((_, q)) => {
            let key = app.session.ds().map(|d| (d.uid, d.revision, roster(app))).ok();
            let pick = &mut app.ui.board_mention;
            if pick.people.as_ref().map(|p| p.0) != key
                && let (Some(key), Ok((people, you))) = (key, figcraft_engine::board::mention_people(&app.session))
            {
                pick.people = Some((key, people, you));
            }
            pick.people.as_ref().map(|(_, people, you)| mention_matches(people, q, you)).unwrap_or_default()
        }
        None => Vec::new(),
    };
    let pick = &mut app.ui.board_mention;
    let at = found.map(|(at, _)| at);
    if pick.at != at {
        pick.sel = 0;
    }
    pick.sel = pick.sel.min(names.len().saturating_sub(1));
    pick.at = at;
    pick.names = names;
}

/// Put the mention of `name` in, in place of the `@query`.
fn choose(app: &mut FigApp, name: &str) {
    app.ui.board_mention.at = None;
    app.ui.board_mention.names.clear();
    app.run("board.mention", json!({"name": name}));
}

/// A key while typing: with the picker open the arrows choose, Enter or Tab puts the mention in and
/// Escape dismisses it. True when the picker took the key.
pub fn key(app: &mut FigApp, key: Key, m: Modifiers) -> bool {
    if m != Modifiers::NONE || !matches!(key, Key::ArrowDown | Key::ArrowUp | Key::Escape | Key::Enter | Key::Tab) {
        return false;
    }
    update(app);
    let pick = &mut app.ui.board_mention;
    if !pick.active() {
        return false;
    }
    let n = pick.names.len();
    match key {
        Key::ArrowDown => pick.sel = (pick.sel + 1) % n,
        Key::ArrowUp => pick.sel = (pick.sel + n - 1) % n,
        Key::Escape => {
            pick.dismissed = pick.at.take();
            pick.names.clear();
        }
        _ => {
            if let Some(name) = pick.names.get(pick.sel).cloned() {
                choose(app, &name);
            }
        }
    }
    true
}

/// The picker under the caret, while it offers names.
pub fn show(app: &mut FigApp, ctx: &Context) {
    update(app);
    if !app.ui.board_mention.active() {
        return;
    }
    let Some(caret) = crate::shortcuts::ime_cursor_rect(app) else { return };
    let t = Tokens::get(ctx);
    let pick = &app.ui.board_mention;
    let mut chosen = None;
    egui::Area::new(Id::unique("board_mention_pick")).order(egui::Order::Foreground).fixed_pos(caret.left_bottom() + vec2(0.0, 4.0)).show(
        ctx,
        |ui| {
            popover_frame(&t).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.set_width(220.0);
                chosen = mention_rows(ui, &pick.names, pick.sel);
                // The keyboard stays in the text: the name the arrows reach is spoken as it changes.
                let (_, live) = ui.allocate_exact_size(vec2(0.0, 0.0), Sense::hover());
                if let Some(name) = pick.names.get(pick.sel) {
                    crate::a11y::announce(&live, name);
                }
            });
        },
    );
    if let Some(name) = chosen {
        choose(app, &name);
    }
}
