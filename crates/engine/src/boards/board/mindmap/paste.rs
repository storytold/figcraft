//! Several topics from one pasted list (`board.mindMapPaste`): every non-empty line of plain text
//! becomes a topic, a line indented further than the one above it hangs under that one, and list
//! markers are dropped. The topics are added through `board.mindMapAdd`, as one undo step.

use figcraft_doc::{BoardItem, MIND_MAX_DEPTH, NodeId};
use serde_json::{Value, json};

use super::super::{Result, Session, bad, id, require, string};
use super::outline::GROWS;
use super::{Branch, MIND_MAX_TEXT, arriving, branches, child_side, map_children, owner_of_text, target};
use crate::EngineError;
use crate::params::id_of;

/// The most topics one paste adds; the rest of a longer list is left out (and said so).
pub const MIND_MAX_PASTED: usize = 200;
/// The longest run of digits a numbered marker (`12.`) has.
const MAX_NUMBER_DIGITS: usize = 3;

/// The topics of pasted `text`, each with its depth (0: the top of the list), in order, and
/// whether some were left out ([`MIND_MAX_PASTED`]). A tab or two spaces at the start of a line is
/// one step in; a line further in than the line above hangs under it, one level deeper whatever
/// its indent, and a line less far in goes back to the level of the line above it as far in. A
/// leading `-`, `*`, `•` or `1.` (or `1)`) and the space after it are dropped, and so are blank
/// lines. `None` when the text holds fewer than two topics: it pastes as text.
pub fn pasted_topics(text: &str) -> Option<(Vec<(usize, String)>, bool)> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let (mut topics, mut more) = (Vec::new(), false);
    // The indents of the lines the next one can hang under, outermost first.
    let mut open: Vec<usize> = Vec::new();
    for line in text.split('\n') {
        let indent = indent_of(line);
        let topic = strip_marker(line.trim()).trim();
        if topic.is_empty() {
            continue;
        }
        if topics.len() == MIND_MAX_PASTED {
            more = true;
            break;
        }
        while open.last().is_some_and(|i| *i >= indent) {
            open.pop();
        }
        topics.push((open.len(), topic.to_string()));
        open.push(indent);
    }
    (topics.len() >= 2).then_some((topics, more))
}

/// How many steps in `line` starts: a tab is one, and so are two spaces.
fn indent_of(line: &str) -> usize {
    let mut halves = 0;
    for c in line.chars() {
        match c {
            '\t' => halves += 2,
            ' ' => halves += 1,
            _ => break,
        }
    }
    halves / 2
}

/// `line` without a list marker at its start: a dash, star or bullet, or a number of up to three
/// digits ending in `.` or `)`, followed by white space or nothing.
fn strip_marker(line: &str) -> &str {
    let rest = if let Some(rest) = line.strip_prefix(['-', '*', '•']) {
        rest
    } else {
        let digits = line.chars().take_while(char::is_ascii_digit).count();
        match line.get(digits..).and_then(|r| r.strip_prefix(['.', ')'])) {
            Some(rest) if (1..=MAX_NUMBER_DIGITS).contains(&digits) => rest,
            _ => return line,
        }
    };
    if rest.is_empty() || rest.starts_with(char::is_whitespace) { rest } else { line }
}

pub(in super::super) fn mind_map_paste(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapPaste";
    require(s, cmd)?;
    let text = string(p, "text").ok_or_else(|| bad(cmd, "`text` is the list to paste, one topic a line"))?;
    let doc = s.doc()?;
    let from = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    if !matches!(doc.get(from)?.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    let bs = branches(doc);
    let first = arriving(&bs, from).is_none();
    let editing = s.ds()?.text_edit.as_ref().and_then(|t| owner_of_text(doc, t.id)) == Some(from);
    // While typing in a node the list goes on after it, as Enter does in the outline; a first node
    // has no siblings, so it takes the list as children.
    let sibling = match string(p, "relation").as_deref() {
        None => editing && !first,
        Some("child") => false,
        Some("sibling") if first => return Err(bad(cmd, "the first node has no siblings: paste the list as its children")),
        Some("sibling") => true,
        Some(other) => return Err(bad(cmd, format!("`relation` is child or sibling, not `{other}`"))),
    };
    let (topics, more) = pasted_topics(&text).ok_or_else(|| bad(cmd, "`text` holds fewer than two topics: paste it as text"))?;
    // The deepest topic must stay within the depth a map is laid out to.
    let top = depth_of(&bs, from) + usize::from(!sibling);
    let deepest = top + topics.iter().map(|t| t.0).max().unwrap_or(0);
    if deepest > MIND_MAX_DEPTH {
        return Err(bad(cmd, format!("the list nests too deep: a mind map goes {MIND_MAX_DEPTH} levels down from its first node")));
    }
    // A topic holds at most as much text as `board.mindMapAdd` keeps: a longer line is refused
    // rather than cut short.
    if let Some(i) = topics.iter().position(|t| t.1.chars().count() > MIND_MAX_TEXT) {
        return Err(bad(cmd, format!("topic {} is longer than {MIND_MAX_TEXT} characters, the most a topic holds: shorten it", i + 1)));
    }
    // Every top-level child goes the same way: the last one in outline order (right, then left,
    // then down) that already has children, so the list lands after all of them, in its order. A
    // node without children grows its usual way.
    let doc = s.doc()?;
    let way = GROWS.into_iter().rev().find(|g| !map_children(doc, &bs, from, *g).is_empty()).unwrap_or_else(|| child_side(&bs, from)).id();
    let made = s.grouped("Paste topics", |s| {
        let mut made = Vec::with_capacity(topics.len());
        // The topic last added at each depth: a deeper line hangs under the one above it.
        let mut path: Vec<NodeId> = Vec::new();
        for (depth, text) in &topics {
            path.truncate(*depth);
            let params = match path.last() {
                Some(parent) => json!({"id": parent, "relation": "child", "text": text}),
                None if sibling => json!({"id": made_top(&made, &topics).unwrap_or(from), "relation": "sibling", "text": text}),
                None => json!({"id": from, "relation": "child", "side": way, "text": text}),
            };
            let r = s.execute("board.mindMapAdd", &params)?;
            let node = id_of(&r["id"]).ok_or_else(|| EngineError::Other("the pasted topic wasn't made".into()))?;
            path.push(node);
            made.push(node);
        }
        s.set_selection(made.clone());
        Ok(made)
    })?;
    Ok(json!({"ids": made, "more": more}))
}

/// The last top-level topic among those `made` so far (they follow `topics` in order).
fn made_top(made: &[NodeId], topics: &[(usize, String)]) -> Option<NodeId> {
    made.iter().zip(topics).rev().find(|(_, (depth, _))| *depth == 0).map(|(n, _)| *n)
}

/// How many branches `node` hangs below its map's first node (a loop of branches stops the count).
fn depth_of(bs: &[Branch], node: NodeId) -> usize {
    let (mut at, mut depth) = (node, 0);
    while depth <= bs.len() {
        let Some(b) = arriving(bs, at) else { break };
        (at, depth) = (b.parent, depth + 1);
    }
    depth
}
