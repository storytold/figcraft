//! The @mention picker while typing in board text: an `@` typed in a sticky, shape, text, mind map
//! node or connector label offers the people `board.people` lists (as the comment composer's picker
//! does); the arrows choose, Enter or Tab or a click puts the mention in (`board.mention`), Escape
//! dismisses it for that `@`.

use std::collections::BTreeMap;
use std::sync::Arc;

use egui::{Context, Id, Key, Modifiers, Sense, vec2};
use figcraft_doc::NodeId;
use serde_json::json;

use crate::FigApp;
use crate::comments::{mention_matches, mention_rows_focus, popover_frame};
use crate::theme::Tokens;

/// The names to offer and your name (`board.people`, made from the cached names mentioned on the
/// board instead of reading every layer), with what they were made from: a hash of who is in the
/// live session under which name, the comments and your name.
#[derive(Clone, Debug)]
struct People {
    roster: u64,
    comments: Vec<figcraft_doc::Comment>,
    names: Vec<String>,
    you: String,
}

/// The names the text layers of a board mention (layers mentioning nobody left out), and the
/// version of the document (uid and contents) they were read from. A new version is caught up with
/// from the layers that changed since ([`figcraft_doc::Document::changed_ids`], which skips what
/// the versions share), so typing after an `@` reads only the layer typed in; the whole board is
/// read when the cache starts, the document is another, or too much changed at once. The version
/// is let go when its document closes ([`forget_closed`]).
#[derive(Clone, Debug, Default)]
struct Mentioned {
    doc: Option<(u64, Arc<figcraft_doc::Document>)>,
    /// By layer id, so in layer order as `board.people` reads them.
    names: BTreeMap<NodeId, Vec<String>>,
}

/// More layers changed at once than this and the whole board is read again.
const CHANGED_AT_MOST: usize = 256;

/// The names text layer `n` mentions.
fn mentioned_in(n: &figcraft_doc::Node) -> Vec<String> {
    n.kind.text().map(|t| t.mentions().into_iter().map(|(_, name)| name.to_string()).collect()).unwrap_or_default()
}

impl Mentioned {
    /// Catch up with document `uid` as `doc`. True when the names mentioned on it changed.
    fn refresh(&mut self, uid: u64, doc: &Arc<figcraft_doc::Document>) -> bool {
        let changed = match &self.doc {
            Some((u, d)) if *u == uid && Arc::ptr_eq(d, doc) => return false,
            Some((u, d)) if *u == uid => doc.changed_ids(d, CHANGED_AT_MOST),
            _ => None,
        };
        let mut differs = false;
        match changed {
            Some(ids) => {
                for id in ids {
                    let now = doc.node(id).map(mentioned_in).unwrap_or_default();
                    let before = if now.is_empty() { self.names.remove(&id) } else { self.names.insert(id, now.clone()) };
                    differs |= before.unwrap_or_default() != now;
                }
            }
            None => {
                figcraft_engine::board::count_board_read();
                let all: BTreeMap<NodeId, Vec<String>> =
                    doc.nodes().map(|n| (n.id, mentioned_in(n))).filter(|(_, names)| !names.is_empty()).collect();
                differs = all != self.names;
                self.names = all;
            }
        }
        self.doc = Some((uid, doc.clone()));
        differs
    }

    /// Every name mentioned on the board, in layer order.
    fn all(&self) -> impl Iterator<Item = &str> {
        self.names.values().flatten().map(String::as_str)
    }
}

/// Let go of the cached version of a document that is no longer open, in every window's picker
/// (each frame of the main window, while it holds its own state and the other windows hold theirs).
pub fn forget_closed(app: &mut FigApp) {
    let docs = &app.session.docs;
    let forget = |pick: &mut BoardMentionPick| {
        if pick.mentioned.doc.as_ref().is_some_and(|(uid, _)| !docs.iter().any(|d| d.uid == *uid)) {
            pick.mentioned = Mentioned::default();
            pick.people = None;
        }
    };
    forget(&mut app.ui.board_mention);
    for w in &mut app.windows.list {
        forget(&mut w.pane.ui.board_mention);
    }
}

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
    /// The `@` dismissed with Escape, while it is still there in the same editing session (the caret
    /// may leave it and come back).
    dismissed: Option<At>,
    people: Option<People>,
    mentioned: Mentioned,
    /// The arrows moved through the names: the one they reached can have the keyboard.
    keyed: bool,
    /// An arrow just moved to a name: it takes the keyboard as it is drawn, once, so the keyboard
    /// moved elsewhere afterwards (F6) stays there.
    take_focus: bool,
    /// The option that has the keyboard (given back to the canvas when the picker closes).
    focused: Option<Id>,
}

impl BoardMentionPick {
    /// It offers names.
    pub fn active(&self) -> bool {
        self.at.is_some() && !self.names.is_empty()
    }

    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Whether a version of a document is kept for the names mentioned on it.
    #[cfg(test)]
    pub(crate) fn holds_document(&self) -> bool {
        self.mentioned.doc.is_some()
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
    if !figcraft_engine::board::takes_mentions(&ds.doc, te.id) {
        return None;
    }
    let (at, q) = ds.doc.node(te.id)?.kind.text()?.mention_trigger(te.caret)?;
    Some(((ds.uid, te.editing_session, te.id, at), q.to_string()))
}

/// Whether the `@` at `at` is still there, in the edit it was typed in.
fn still_there(app: &FigApp, (uid, session, id, at): At) -> bool {
    let Ok(ds) = app.session.ds() else { return false };
    let editing = ds.text_edit.as_ref().is_some_and(|te| te.editing_session == session && te.id == id);
    ds.uid == uid && editing && ds.doc.node(id).and_then(|n| n.kind.text()).is_some_and(|t| t.characters.chars().nth(at) == Some('@'))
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
    // A dismissal lasts while its `@` is there in that edit: once it is gone (or the edit ended), a new
    // `@` there offers names again.
    if let Some(d) = app.ui.board_mention.dismissed
        && !still_there(app, d)
    {
        app.ui.board_mention.dismissed = None;
    }
    let found = query(app).filter(|(at, _)| app.ui.board_mention.dismissed != Some(*at));
    let names = match &found {
        Some((_, q)) => {
            let roster = roster(app);
            // Who you are now (Your name may have changed in Preferences): your name isn't offered.
            let you = figcraft_engine::cmd::comment::acting_name(&app.session);
            let ds = app.session.ds().ok();
            let comments = ds.map(|d| &d.doc.comments);
            // The names mentioned on the board are caught up with on every edit, but only the layers
            // that changed are read again; a frame with the same document (the query or the choice
            // changed) reads nothing of it.
            let pick = &mut app.ui.board_mention;
            let same = ds.is_some_and(|d| pick.mentioned.doc.as_ref().is_some_and(|(u, doc)| *u == d.uid && Arc::ptr_eq(doc, &d.doc)));
            let mentions_changed = ds.is_some_and(|d| pick.mentioned.refresh(d.uid, &d.doc));
            let fresh = !mentions_changed
                && pick.people.as_ref().is_some_and(|p| p.roster == roster && p.you == you && (same || Some(&p.comments) == comments));
            // Made from the cached names, so a new `@` or a change on the board reads no layer.
            if !fresh && let Ok((names, you)) = figcraft_engine::board::mention_people_with(&app.session, app.ui.board_mention.mentioned.all()) {
                let comments = comments.cloned().unwrap_or_default();
                app.ui.board_mention.people = Some(People { roster, comments, names, you });
            }
            app.ui.board_mention.people.as_ref().map(|p| mention_matches(&p.names, q, &p.you)).unwrap_or_default()
        }
        None => Vec::new(),
    };
    let pick = &mut app.ui.board_mention;
    let at = found.map(|(at, _)| at);
    if pick.at != at {
        pick.sel = 0;
        pick.keyed = false;
    }
    pick.sel = pick.sel.min(names.len().saturating_sub(1));
    pick.at = at;
    pick.names = names;
}

/// [`update`], for a window that draws no frame in a test.
#[cfg(test)]
pub(crate) fn update_now(app: &mut FigApp) {
    update(app);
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
        Key::ArrowDown => (pick.sel, pick.keyed, pick.take_focus) = ((pick.sel + 1) % n, true, true),
        Key::ArrowUp => (pick.sel, pick.keyed, pick.take_focus) = ((pick.sel + n - 1) % n, true, true),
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
    // The caret is laid out only while the picker shows.
    let caret = if app.ui.board_mention.active() { crate::shortcuts::ime_cursor_rect(app) } else { None };
    let Some(caret) = caret else {
        release(app, ctx);
        return;
    };
    let t = Tokens::get(ctx);
    let pick = &app.ui.board_mention;
    // A name has the keyboard (or had it, and typing narrowed the names so its row went): the name
    // now chosen takes it. The keyboard moved elsewhere (F6, another control) stays there.
    let owns = pick.keyed && pick.focused.is_some() && ctx.memory(|m| m.focused().is_none_or(|f| Some(f) == pick.focused));
    let take = pick.take_focus || owns;
    let (mut chosen, mut focused) = (None, None);
    egui::Area::new(Id::unique("board_mention_pick")).order(egui::Order::Foreground).fixed_pos(caret.left_bottom() + vec2(0.0, 4.0)).show(
        ctx,
        |ui| {
            popover_frame(&t).inner_margin(egui::Margin::same(6)).show(ui, |ui| {
                ui.set_width(220.0);
                // The arrows move the keyboard to the name they reach; typing goes on in the text
                // all the same. While no name has it, the chosen name is spoken as it changes.
                (chosen, focused) = mention_rows_focus(ui, &pick.names, pick.sel, pick.keyed, take);
                let (_, live) = ui.allocate_exact_size(vec2(0.0, 0.0), Sense::hover());
                if !take && let Some(name) = pick.names.get(pick.sel) {
                    crate::a11y::announce(&live, name);
                }
            });
        },
    );
    app.ui.board_mention.take_focus = false;
    if focused.is_some() {
        app.ui.board_mention.focused = focused;
        crate::a11y::set_canvas_part(ctx, focused);
    }
    if let Some(name) = chosen {
        choose(app, &name);
    }
}

/// The picker closed: the canvas takes the keyboard back from the option that had it.
fn release(app: &mut FigApp, ctx: &Context) {
    (app.ui.board_mention.keyed, app.ui.board_mention.take_focus) = (false, false);
    let Some(row) = app.ui.board_mention.focused.take() else { return };
    crate::a11y::set_canvas_part(ctx, None);
    let had = ctx.memory(|m| m.focused().is_none_or(|f| f == row));
    if had && let Some(c) = crate::a11y::canvas_id(ctx) {
        ctx.memory_mut(|m| m.request_focus(c));
    }
}
