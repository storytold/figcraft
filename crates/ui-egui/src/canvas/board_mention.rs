//! The @mention picker while typing in board text: an `@` typed in a sticky, shape, text, mind map
//! node or connector label offers the people `board.people` lists (as the comment composer's picker
//! does); the arrows choose, Enter or Tab or a click puts the mention in (`board.mention`), Escape
//! dismisses it for that `@`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{Context, Id, Key, Modifiers, Sense, vec2};
use figcraft_doc::NodeId;
use serde_json::json;

use crate::FigApp;
use crate::comments::{mention_matches, mention_rows, popover_frame};
use crate::theme::Tokens;

/// What `board.people` was read for: the `@` typed (the names already mentioned in the file are
/// read once for it, not on every key typed after it) and a hash of who is in the live session
/// under which name. The comments it was read with are kept beside it.
type PeopleKey = (At, u64);

/// `board.people` and your name as last read, with what they were read for.
#[derive(Clone, Debug)]
struct People {
    key: PeopleKey,
    comments: Vec<figcraft_doc::Comment>,
    names: Vec<String>,
    you: String,
}

/// The names each text layer of the board mentions, with the layer as they were read from it: a
/// layer is read again only when it changed (another layer than the one typed in, when someone else
/// or a command edits the board), so typing after an `@` reads no other layer's text.
#[derive(Clone, Debug, Default)]
struct Mentioned(HashMap<NodeId, (Arc<figcraft_doc::Node>, Vec<String>)>);

impl Mentioned {
    /// Catch up with `doc`. True when the names mentioned on it changed.
    fn refresh(&mut self, doc: &figcraft_doc::Document) -> bool {
        let mut changed = false;
        let mut seen = HashSet::new();
        for n in doc.nodes() {
            let (Some(t), Some(arc)) = (n.kind.text(), doc.node_arc(n.id)) else { continue };
            seen.insert(n.id);
            if self.0.get(&n.id).is_some_and(|(a, _)| Arc::ptr_eq(a, arc)) {
                continue;
            }
            let names: Vec<String> = t.mentions().into_iter().map(|(_, name)| name.to_string()).collect();
            let old = self.0.insert(n.id, (arc.clone(), names.clone()));
            changed |= old.map(|(_, o)| o).unwrap_or_default() != names;
        }
        self.0.retain(|id, (_, names)| {
            let keep = seen.contains(id);
            changed |= !keep && !names.is_empty();
            keep
        });
        changed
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
        Some((at, q)) => {
            let key = (*at, roster(app));
            let comments = app.session.doc().map(|d| &d.comments).ok();
            // The names mentioned on the board are caught up with on every edit, but only the layers
            // that changed are read again.
            let pick = &mut app.ui.board_mention;
            let mentions_changed = app.session.doc().map(|d| pick.mentioned.refresh(d)).unwrap_or(false);
            let fresh = !mentions_changed && pick.people.as_ref().is_some_and(|p| p.key == key && Some(&p.comments) == comments);
            if !fresh && let Ok((names, you)) = figcraft_engine::board::mention_people(&app.session) {
                let comments = comments.cloned().unwrap_or_default();
                app.ui.board_mention.people = Some(People { key, comments, names, you });
            }
            app.ui.board_mention.people.as_ref().map(|p| mention_matches(&p.names, q, &p.you)).unwrap_or_default()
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
