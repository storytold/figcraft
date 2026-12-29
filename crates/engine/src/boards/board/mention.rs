//! @mentions in board text (gap 24): `board.mention` puts one in a sticky, shape, text or
//! connector label, as the `@` picker does while typing; `board.mentions` lists them, and
//! `board.people` gives the names the picker offers. A mention is a run of the text whose style
//! names the person ([`figcraft_doc::TextStyle::mention`]), so it saves and syncs as the text does.

use figcraft_color::{Color, Paint};
use figcraft_doc::{BoardItem, Document, NodeId, NodeKind, TextStyle};
use serde_json::{Value, json};

use super::edit::{label_of, set_label};
use super::items::{owner_of_text, text_of};
use super::{is_code_text, require};
use crate::cmd::comment::{acting_name, names_once, people_and_mentioned};
use crate::params::{get, opt_id, string};
use crate::{Result, Session, bad, textedit};

/// A mention's colour: a blue that reads on white and on every sticky colour.
const MENTION_INK: Color = Color::from_rgb8_const(0x1A, 0x5C, 0xD6);
/// The longest name a mention takes (characters).
const MAX_NAME: usize = 80;

/// How a mention looks: bold, in [`MENTION_INK`].
fn mention_look(s: &mut TextStyle) {
    s.fills = Some(vec![Paint::solid(MENTION_INK)]);
    s.set_font_style("Bold");
}

/// `name`: who to mention, a leading `@` dropped.
fn name_param(cmd: &str, p: &Value) -> Result<String> {
    let name = string(p, "name").unwrap_or_default();
    let name = name.trim().trim_start_matches('@').trim();
    if !mentionable_name(name) {
        return Err(bad(cmd, format!("`name` is a person's name of 1 to {MAX_NAME} characters on one line")));
    }
    Ok(name.to_string())
}

/// Whether text layer `text` takes mentions: not a code block's text, nor a widget's editable field
/// (its plugin keeps only the characters, as long as its settings allow).
pub fn takes_mentions(doc: &Document, text: NodeId) -> bool {
    !is_code_text(doc, text) && crate::extensions::widgets::field_of(doc, text).is_none()
}

/// Whether `name` is one a mention takes: 1 to [`MAX_NAME`] characters, no control characters.
pub fn mentionable_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_NAME && !name.chars().any(char::is_control)
}

/// The board object text `text` belongs to (a label's connector), or the text itself.
fn object_of(doc: &Document, text: NodeId) -> NodeId {
    match owner_of_text(doc, text) {
        Some(o) => match doc.node(o).and_then(|n| n.board.clone()) {
            Some(BoardItem::Label { connector }) => connector,
            _ => o,
        },
        None => text,
    }
}

/// The text layer of `id`: itself when it is one, a connector's label's text, else a board
/// object's text.
fn text_target(doc: &Document, id: NodeId) -> Option<NodeId> {
    let n = doc.node(id)?;
    match (&n.kind, &n.board) {
        (NodeKind::Text(_), _) => Some(id),
        (_, Some(BoardItem::Connector(_))) => label_of(doc, id).and_then(|l| text_of(doc, l)),
        _ => text_of(doc, id),
    }
}

/// `board.mention`: while typing, the mention goes in place of the selection or the `@query` before
/// the caret; otherwise at the end of `id`'s text (a connector without a label gets one).
pub(super) fn mention_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mention";
    require(s, cmd)?;
    let name = name_param(cmd, p)?;
    let id = opt_id(cmd, p, "id")?;
    let edited = s.ds()?.text_edit.as_ref().map(|t| t.id);
    let editing = edited.filter(|t| id.is_none_or(|i| s.doc().is_ok_and(|d| text_target(d, i) == Some(*t))));
    let code = |doc: &Document, t: NodeId| {
        if is_code_text(doc, t) {
            Err(bad(cmd, "code blocks take no mentions"))
        } else if !takes_mentions(doc, t) {
            Err(bad(cmd, "a widget's fields take no mentions"))
        } else {
            Ok(t)
        }
    };
    if let Some(t) = editing {
        code(s.doc()?, t)?;
        textedit::insert_mention(s, &name, mention_look)?;
        return Ok(json!({"id": object_of(s.doc()?, t), "text": t, "name": name}));
    }
    let target = match id {
        Some(i) => i,
        None => match s.selection().as_slice() {
            [one] => *one,
            _ => return Err(bad(cmd, "select one sticky, shape, text or connector, or give `id`")),
        },
    };
    let doc = s.doc_mut()?;
    let is_connector = matches!(doc.get(target)?.board, Some(BoardItem::Connector(_)));
    let (text, made) = match text_target(doc, target) {
        Some(t) => (t, false),
        // A connector without a label gets one, holding a bare `@` the mention then replaces.
        None if is_connector => {
            let label = set_label(doc, target, "@")?;
            (label.and_then(|l| text_of(doc, l)).ok_or_else(|| bad(cmd, "the connector's label couldn't be made"))?, true)
        }
        None => return Err(bad(cmd, "`id` is a sticky, shape, text or connector")),
    };
    code(doc, text)?;
    let NodeKind::Text(t) = &mut doc.get_mut(text)?.kind else { return Err(bad(cmd, "that has no text")) };
    if made {
        let n = t.char_count();
        t.replace_range(0, n, "");
    }
    let mut at = t.char_count();
    if t.characters.chars().next_back().is_some_and(|c| !c.is_whitespace()) {
        t.replace_range(at, at, " ");
        at += 1;
    }
    let typed = format!("@{name}");
    t.replace_range(at, at, &typed);
    t.mark_mention(at, at + typed.chars().count(), &name, mention_look);
    Ok(json!({"id": object_of(doc, text), "text": text, "name": name}))
}

/// The pages `page` names: one (default the current), or every page for `"all"`.
fn pages(cmd: &str, s: &Session, p: &Value) -> Result<Vec<NodeId>> {
    let doc = s.doc()?;
    match get(p, "page") {
        None => Ok(vec![s.ds()?.page]),
        Some(Value::String(a)) if a == "all" => Ok(doc.pages.clone()),
        Some(_) => {
            let page = opt_id(cmd, p, "page")?.filter(|pg| doc.pages.contains(pg));
            page.map(|pg| vec![pg]).ok_or_else(|| bad(cmd, "`page` is a page id, or \"all\""))
        }
    }
}

/// Every mention in the text on `pages`: the object holding it, its text layer, the name and its
/// char range, in layer order.
fn mentions_on(doc: &Document, pages: &[NodeId]) -> Vec<Value> {
    let mut out = Vec::new();
    for page in pages {
        for id in doc.subtree(*page) {
            let Some(NodeKind::Text(t)) = doc.node(id).map(|n| &n.kind) else { continue };
            for (r, name) in t.mentions() {
                out.push(json!({"id": object_of(doc, id), "text": id, "page": page, "name": name, "start": r.start, "end": r.end}));
            }
        }
    }
    out
}

/// `board.mentions`.
pub(super) fn mentions_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mentions";
    require(s, cmd)?;
    let pages = pages(cmd, s, p)?;
    Ok(json!({"mentions": mentions_on(s.doc()?, &pages)}))
}

thread_local! {
    /// How many times this thread read every layer of a board for the names mentioned on it.
    static BOARD_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread read every layer of a board for the names mentioned on it
/// ([`mention_people`], or a cache filling itself through [`count_board_read`]): a caller that keeps
/// its own cache checks it reads the board only when it has to.
pub fn board_reads() -> u64 {
    BOARD_READS.with(std::cell::Cell::get)
}

/// Count a read of every layer of a board for the names mentioned on it ([`board_reads`]).
pub fn count_board_read() {
    BOARD_READS.with(|n| n.set(n.get() + 1));
}

/// The names to mention, and yours: the people of the live session, everyone in the comments and
/// every name already mentioned in comments or board text, once each in any case.
pub fn mention_people(s: &Session) -> Result<(Vec<String>, String)> {
    count_board_read();
    let doc = s.doc()?;
    let board: Vec<&str> = doc.nodes().filter_map(|n| n.kind.text()).flat_map(|t| t.mentions().into_iter().map(|(_, n)| n)).collect();
    mention_people_with(s, board)
}

/// [`mention_people`] with the names mentioned in board text given, in layer order (by a caller
/// that keeps them up to date itself instead of reading every layer).
pub fn mention_people_with<'a>(s: &Session, board: impl IntoIterator<Item = &'a str>) -> Result<(Vec<String>, String)> {
    let you = acting_name(s);
    let comments = people_and_mentioned(s.doc()?, &you);
    let live = s.live().peers.values().map(|p| p.name.as_str());
    let board = board.into_iter().map(|n| -> &str { n });
    // Only names `board.mention` takes: a comment author's name may be longer or hold control chars.
    let people = names_once(live.chain(comments.iter().map(String::as_str)).chain(board).filter(|n| mentionable_name(n.trim())));
    Ok((people, you))
}

/// `board.people`.
pub(super) fn people_cmd(s: &mut Session, _: &Value) -> Result<Value> {
    require(s, "board.people")?;
    let (people, you) = mention_people(s)?;
    Ok(json!({"people": people, "you": you}))
}
