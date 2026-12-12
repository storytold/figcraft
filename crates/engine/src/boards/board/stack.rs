//! Sticky stacks: stickies dropped on one another pile up in a [`BoardItem::Stack`], a frame
//! holding them (the first at the bottom) with a badge counting them on top. The stack is picked
//! and moved as one; it fans out into a row or piles up again (`board.stackLayout`), or spreads
//! into a grid of loose stickies (`board.spreadStack`).
//!
//! A drag, a nudge and `transform.move` drop what they move ([`stack_drops`]): a sticky whose
//! middle lands on another sticky or a stack joins it, one moved off its stack leaves it. Other
//! edits that move stickies (rotating, aligning, resizing, auto layout) stack nothing.
//! [`settle_stacks`] keeps stacks in shape in the normalize pass, so undo and live-session edits
//! end the same: a touched stack lays its stickies out again, counts them and goes when fewer
//! than two are left.

use std::collections::BTreeSet;

use figcraft_color::{Color, Paint};
use figcraft_doc::{BoardItem, Document, Node, NodeId, NodeKind, Sizing, StackLayout, TextAlignH, TextAutoResize, TextData};
use figcraft_geom::{Affine, Point};
use serde_json::{Value, json};

use super::items::add;
use super::{EngineError, INK, Result, STICKY_GAP, Session, bad, is_board, num, opt_id, req_string, req_targets, require};

/// How far each sticky of a pile lies below and right of the one under it.
pub const STACK_STEP: f64 = 6.0;
/// How many stickies of a pile step: the ones above lie on the last that did, so a tall stack
/// stays compact.
const STACK_STEPS: f64 = 4.0;
/// The most stickies one stack holds.
pub const STACK_MAX: usize = 500;
/// The count badge: its layer name, text size and padding (across, down).
const BADGE: &str = "Count";
const BADGE_TEXT: f64 = 12.0;
const BADGE_PAD: (f64, f64) = (8.0, 3.0);

fn is_sticky(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| matches!(n.board, Some(BoardItem::Sticky { .. })))
}

fn layout_of(doc: &Document, id: NodeId) -> Option<StackLayout> {
    match doc.node(id)?.board {
        Some(BoardItem::Stack { layout }) => Some(layout),
        _ => None,
    }
}

/// The stack sticky `id` lies in, if any.
pub fn stack_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let p = doc.node(id)?.parent?;
    layout_of(doc, p).map(|_| p)
}

/// The stickies of stack `id`, bottom first.
pub fn stack_stickies(doc: &Document, id: NodeId) -> Vec<NodeId> {
    doc.node(id).map(|n| n.children.iter().copied().filter(|c| is_sticky(doc, *c)).collect()).unwrap_or_default()
}

/// Stack `id`'s count badge.
fn badge_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.node(id)?.children.iter().copied().find(|c| doc.node(*c).is_some_and(|k| is_count(k) && matches!(k.kind, NodeKind::Frame)))
}

/// The number on badge `badge`: the text the stack made for it.
fn badge_text(doc: &Document, badge: NodeId) -> Option<NodeId> {
    doc.node(badge)?.children.iter().copied().find(|c| doc.node(*c).is_some_and(|k| is_count(k) && matches!(k.kind, NodeKind::Text(_))))
}

/// Whether `n` is part of a count badge a stack made ([`BoardItem::StackCount`]): what tells it
/// from other layers, whatever their names, kinds or order.
fn is_count(n: &Node) -> bool {
    n.board == Some(BoardItem::StackCount)
}

/// Whether `id` lies in a component instance, whose layers follow their main component (a stack
/// made there would be undone by it).
fn in_instance(doc: &Document, id: NodeId) -> bool {
    doc.ancestors(id).iter().any(|a| doc.node(*a).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. })))
}

/// Set `id`'s place in its parent to `at`, when it is elsewhere.
fn put(doc: &mut Document, id: NodeId, at: (f64, f64)) {
    let to = Affine::translate(at);
    // Read first: `node_mut` marks the layer changed even when nothing is written.
    if doc.node(id).is_some_and(|n| n.transform != to)
        && let Some(n) = doc.node_mut(id)
    {
        n.transform = to;
    }
}

/// Set `id`'s size to `size`, when it is another.
fn resize(doc: &mut Document, id: NodeId, (w, h): (f64, f64)) {
    if doc.node(id).is_some_and(|n| n.width != w || n.height != h)
        && let Some(n) = doc.node_mut(id)
    {
        (n.width, n.height) = (w, h);
    }
}

/// A new stack in place of sticky `under`, holding it.
fn make_stack(doc: &mut Document, under: NodeId) -> Result<NodeId> {
    let n = doc.get(under)?;
    let parent = n.parent.ok_or_else(|| EngineError::Other("a sticky with no parent".into()))?;
    let (transform, w, h) = (n.transform, n.width, n.height);
    let index = doc.index_in_parent(under);
    let id = doc.alloc_id();
    let mut k = Node::new(id, NodeKind::Frame, "Stack", w, h);
    k.transform = transform;
    k.fills.clear();
    k.clip = false;
    k.board = Some(BoardItem::Stack { layout: StackLayout::Pile });
    doc.insert(k, parent, index)?;
    doc.reparent(under, id, Some(0))?;
    Ok(id)
}

/// Put sticky `sticky` on top of stack `stack` (under its badge).
fn join(doc: &mut Document, sticky: NodeId, stack: NodeId) -> Result<()> {
    let at = badge_of(doc, stack).and_then(|b| doc.index_in_parent(b));
    doc.reparent(sticky, stack, at)?;
    Ok(())
}

/// A count badge on top of stack `stack`: a dark pill holding a white number.
fn make_badge(doc: &mut Document, stack: NodeId) -> Result<NodeId> {
    let badge = add(doc, stack, NodeKind::Frame, BADGE, (0.0, 0.0), (1.0, 1.0), |n| {
        n.fills = vec![Paint::solid(INK)];
        n.clip = false;
        n.board = Some(BoardItem::StackCount);
    })?;
    make_count(doc, badge)?;
    Ok(badge)
}

/// The number in badge `badge` (made again when it was deleted).
fn make_count(doc: &mut Document, badge: NodeId) -> Result<NodeId> {
    let mut td = TextData { auto_resize: TextAutoResize::WidthAndHeight, align_h: TextAlignH::Center, ..TextData::default() };
    td.style.font_size = BADGE_TEXT;
    // Hugging its number, as an auto-width text is (a drop makes the badge after that is settled).
    add(doc, badge, NodeKind::Text(td.into()), "Count", (0.0, 0.0), (1.0, 1.0), |n| {
        n.fills = vec![Paint::solid(Color::WHITE)];
        (n.child_layout.sizing_h, n.child_layout.sizing_v) = (Sizing::Hug, Sizing::Hug);
        n.board = Some(BoardItem::StackCount);
    })
}

/// Where stack `stack`'s badge says `count`: over the stack's top right corner, `size` being the
/// stack's.
fn set_badge(doc: &mut Document, stack: NodeId, count: usize, size: (f64, f64)) -> Result<()> {
    let badge = match badge_of(doc, stack) {
        Some(b) => b,
        None => make_badge(doc, stack)?,
    };
    // On top of the stickies.
    if doc.node(stack).and_then(|n| n.children.last()) != Some(&badge) {
        doc.place(badge, stack, usize::MAX)?;
    }
    let text = match badge_text(doc, badge) {
        Some(t) => t,
        None => make_count(doc, badge)?,
    };
    let count = count.to_string();
    // Read first: a write marks the layer changed even when it changes nothing.
    let stale = doc.node(text).is_some_and(|n| matches!(&n.kind, NodeKind::Text(td) if td.characters != count));
    if stale
        && let Some(n) = doc.node_mut(text)
        && let NodeKind::Text(td) = &mut n.kind
    {
        td.characters = count;
    }
    let (tw, th) = doc.node(text).and_then(figcraft_text::auto_size).unwrap_or((BADGE_TEXT, BADGE_TEXT * 1.2));
    let h = th + 2.0 * BADGE_PAD.1;
    let w = (tw + 2.0 * BADGE_PAD.0).max(h);
    resize(doc, text, (tw, th));
    put(doc, text, ((w - tw) / 2.0, BADGE_PAD.1));
    resize(doc, badge, (w, h));
    put(doc, badge, (size.0 - w / 2.0, -h / 2.0));
    if doc.node(badge).is_some_and(|n| n.corners.radii != [h / 2.0; 4])
        && let Some(n) = doc.node_mut(badge)
    {
        n.corners.radii = [h / 2.0; 4];
    }
    Ok(())
}

/// A stack holds only its stickies and its count badge: any other layer that got into stack `id`
/// (a reparent, a paste, a peer's edit) goes out to the stack's parent, just above it, keeping its
/// place on the page, so laying the stack out, dissolving or spreading it never deletes it.
fn evict_strays(doc: &mut Document, id: NodeId) -> Result<()> {
    let badge = badge_of(doc, id);
    let mut strays: Vec<NodeId> = doc.get(id)?.children.iter().copied().filter(|c| Some(*c) != badge && !is_sticky(doc, *c)).collect();
    // The badge holds its count and nothing else.
    if let Some(b) = badge {
        let text = badge_text(doc, b);
        strays.extend(doc.get(b)?.children.iter().copied().filter(|c| Some(*c) != text));
    }
    let Some(parent) = doc.get(id)?.parent.filter(|_| !strays.is_empty()) else { return Ok(()) };
    for c in strays {
        let at = doc.index_in_parent(id).map(|i| i + 1);
        doc.reparent(c, parent, at)?;
    }
    Ok(())
}

/// Lay stack `id` out: its stickies where its layout puts them, its box around them and its badge
/// counting them. With fewer than two stickies the stack goes, a last sticky staying where it is.
pub(super) fn lay_out(doc: &mut Document, id: NodeId) -> Result<()> {
    let Some(layout) = layout_of(doc, id) else { return Ok(()) };
    evict_strays(doc, id)?;
    let stickies = stack_stickies(doc, id);
    if stickies.len() < 2 {
        let parent = doc.get(id)?.parent;
        if let (Some(&last), Some(parent)) = (stickies.first(), parent) {
            let at = doc.index_in_parent(id);
            doc.reparent(last, parent, at)?;
        }
        doc.remove(id)?;
        return Ok(());
    }
    let (mut size, mut x, mut step) = ((0.0_f64, 0.0_f64), 0.0, 0.0);
    for &s in &stickies {
        let Some((w, h)) = doc.node(s).map(|n| (n.width, n.height)) else { continue };
        let at = match layout {
            StackLayout::Pile => {
                let at = (step * STACK_STEP, step * STACK_STEP);
                step = (step + 1.0).min(STACK_STEPS);
                at
            }
            StackLayout::Fan => {
                let at = (x, 0.0);
                x += w + STICKY_GAP;
                at
            }
        };
        put(doc, s, at);
        size = (size.0.max(at.0 + w), size.1.max(at.1 + h));
    }
    resize(doc, id, size);
    set_badge(doc, id, stickies.len(), size)
}

/// The stack or loose sticky a sticky `s` moved with `moved` and let go with its middle at `mid`
/// lands on: on its page, shown, unlocked, neither moved with it nor inside a layer that was, and
/// the topmost on the canvas when several are.
fn drop_target(doc: &Document, s: NodeId, mid: Point, moved: &[NodeId]) -> Option<NodeId> {
    let page = doc.page_of(s)?;
    let own = stack_of(doc, s);
    let takes = |n: &Node| match n.board {
        Some(BoardItem::Stack { .. }) => stack_stickies(doc, n.id).len() < STACK_MAX,
        Some(BoardItem::Sticky { .. }) => stack_of(doc, n.id).is_none(),
        _ => false,
    };
    // The page in paint order, bottom to top: the last layer that takes the drop is on top.
    let (mut top, mut todo) = (None, vec![page]);
    while let Some(id) = todo.pop() {
        let Some(n) = doc.node(id) else { continue };
        // A hidden, locked or moving layer takes nothing, and nor does anything inside it.
        if id != page && (!n.visible || n.locked || moved.contains(&id)) {
            continue;
        }
        if id != s && Some(id) != own && takes(n) && !in_instance(doc, id) && doc.world_bounds(id).is_some_and(|r| r.contains(mid)) {
            top = Some(id);
        }
        todo.extend(n.paint_order().rev());
    }
    top
}

/// The selection after a drag that ended: a sticky the drop put in a stack (one it was not in when
/// the drag began, `before`) stands for its stack, so the stack is what is selected.
pub fn select_stacks(before: &Document, doc: &Document, selection: &[NodeId]) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::with_capacity(selection.len());
    for &i in selection {
        let now = stack_of(doc, i).filter(|k| stack_of(before, i) != Some(*k)).unwrap_or(i);
        if !out.contains(&now) {
            out.push(now);
        }
    }
    out
}

/// Whether `id` is a sticky stack.
pub fn is_stack(doc: &Document, id: NodeId) -> bool {
    layout_of(doc, id).is_some()
}

/// Stacks with something in them touched (edited, added or removed).
fn touched_stacks(doc: &Document, before: &Document, touched: &BTreeSet<NodeId>) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    for &t in touched {
        if doc.contains(t) {
            out.extend(std::iter::once(t).chain(doc.ancestors(t)).filter(|a| layout_of(doc, *a).is_some()));
        } else if let Some(p) = before.node(t).and_then(|n| n.parent).filter(|p| layout_of(doc, *p).is_some()) {
            out.insert(p);
        }
    }
    out
}

/// Sticky `s`, moved by itself: it stays in its stack while its middle is on it, else leaves it,
/// and joins the stack or sticky it lands on. Returns the stacks to lay out.
fn drop_sticky(doc: &mut Document, s: NodeId, moved: &[NodeId]) -> Vec<NodeId> {
    let Some(mid) = doc.world_bounds(s).map(|r| r.center()) else { return Vec::new() };
    let own = stack_of(doc, s);
    if let Some(k) = own
        && doc.world_bounds(k).is_some_and(|r| r.contains(mid))
    {
        return vec![k];
    }
    let target = drop_target(doc, s, mid, moved);
    let mut stale = Vec::new();
    if let Some(k) = own {
        // Pulled off its stack: it lands beside it, above it.
        let parent = doc.node(k).and_then(|n| n.parent);
        let at = doc.index_in_parent(k).map(|i| i + 1);
        if let Some(p) = parent
            && doc.reparent(s, p, at).is_ok()
        {
            stale.push(k);
        }
    }
    let Some(t) = target else { return stale };
    let k = if layout_of(doc, t).is_some() { Ok(t) } else { make_stack(doc, t) };
    if let Ok(k) = k
        && join(doc, s, k).is_ok()
    {
        // In place now, so the next sticky dropped sees it where it ends.
        let _ = lay_out(doc, k);
        stale.push(k);
    }
    stale
}

/// After layout: touched stacks lay themselves out again (a stack in place is not written to, so
/// the pass is idempotent). Drops are not decided here: a rotation, alignment, resize or auto
/// layout moves stickies too, and stacks nothing ([`stack_drops`] does, for the moves that drop).
pub(crate) fn settle_stacks(doc: &mut Document, before: &Document, touched: &BTreeSet<NodeId>) {
    if !is_board(doc) || touched.is_empty() {
        return;
    }
    for k in touched_stacks(doc, before, touched) {
        let _ = lay_out(doc, k);
    }
}

/// Layers `dropped` were let go after a drag, a nudge or `transform.move`: each sticky among them
/// stays in its stack while its middle is on it, else leaves it, and joins the sticky or stack it
/// lands on. Nothing in `moving` (the whole moved selection, `dropped` included) is a target.
/// Whether a stack was laid out.
pub fn stack_drops(doc: &mut Document, dropped: &[NodeId], moving: &[NodeId]) -> bool {
    if !is_board(doc) {
        return false;
    }
    let stickies: Vec<NodeId> = dropped.iter().copied().filter(|s| is_sticky(doc, *s) && !in_instance(doc, *s)).collect();
    let mut changed = false;
    for s in stickies {
        for k in drop_sticky(doc, s, moving) {
            changed = true;
            let _ = lay_out(doc, k);
        }
    }
    changed
}

/// The stack a command acts on: `id`, else the selection's first layer; a sticky in a stack stands
/// for its stack.
fn stack_param(cmd: &str, s: &Session, p: &Value) -> Result<NodeId> {
    let doc = s.doc()?;
    let t = match opt_id(cmd, p, "id")? {
        Some(t) => t,
        None => s.selection().first().copied().ok_or_else(|| EngineError::Disabled(cmd.into(), "select a sticky stack first".into()))?,
    };
    doc.get(t)?;
    if layout_of(doc, t).is_some() { Ok(t) } else { stack_of(doc, t).ok_or_else(|| bad(cmd, "that isn't a sticky stack")) }
}

/// The stickies `targets` name, in order (a stack names its own, bottom first), and the stack the
/// first lies in or is.
fn stickies_named(cmd: &str, doc: &Document, targets: &[NodeId]) -> Result<(Vec<NodeId>, Option<NodeId>)> {
    let mut out: Vec<NodeId> = Vec::new();
    let mut base = None;
    for (i, &t) in targets.iter().enumerate() {
        if in_instance(doc, t) {
            return Err(bad(cmd, "stickies in a component instance can't be stacked"));
        }
        let named = if layout_of(doc, t).is_some() {
            stack_stickies(doc, t)
        } else if is_sticky(doc, t) {
            vec![t]
        } else {
            return Err(bad(cmd, format!("{t} isn't a sticky or a sticky stack")));
        };
        if i == 0 {
            base = if layout_of(doc, t).is_some() { Some(t) } else { stack_of(doc, t) };
        }
        for st in named {
            if !out.contains(&st) {
                out.push(st);
            }
        }
    }
    Ok((out, base))
}

/// `board.stack`: the stickies and stacks given (or selected) as one stack where the first one is.
pub(super) fn stack_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.stack";
    require(s, cmd)?;
    let targets = req_targets(cmd, s, p)?;
    let (stickies, base) = stickies_named(cmd, s.doc()?, &targets)?;
    if stickies.len() < 2 {
        return Err(bad(cmd, "a stack takes two stickies or more"));
    }
    // What the stack holds in the end: its own stickies (named or not) and the others.
    let doc = s.doc()?;
    let own = base.map(|k| stack_stickies(doc, k)).unwrap_or_default();
    let total = own.len() + stickies.iter().filter(|st| !own.contains(st)).count();
    if total > STACK_MAX {
        return Err(bad(cmd, format!("a stack takes at most {STACK_MAX} stickies")));
    }
    let doc = s.doc_mut()?;
    let first = stickies.first().copied().ok_or_else(|| bad(cmd, "nothing to stack"))?;
    let k = match base {
        Some(k) => k,
        None => make_stack(doc, first)?,
    };
    // The stacks the others leave: emptied, they go.
    let mut left = BTreeSet::new();
    for &st in &stickies {
        if let Some(old) = stack_of(doc, st).filter(|o| *o != k) {
            left.insert(old);
        }
        if stack_of(doc, st) != Some(k) {
            join(doc, st, k)?;
        }
    }
    lay_out(doc, k)?;
    for old in left {
        lay_out(doc, old)?;
    }
    let count = stack_stickies(doc, k).len();
    s.set_selection(vec![k]);
    Ok(json!({"id": k, "count": count, "stickies": stack_stickies(s.doc()?, k)}))
}

/// `board.stackLayout`: pile a stack up, or fan it out in a row.
pub(super) fn stack_layout_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.stackLayout";
    require(s, cmd)?;
    let v = req_string(cmd, p, "layout")?;
    let layout = StackLayout::from_id(&v).ok_or_else(|| bad(cmd, format!("`layout` is pile or fan, not `{v}`")))?;
    let k = stack_param(cmd, s, p)?;
    let doc = s.doc_mut()?;
    if layout_of(doc, k) != Some(layout) {
        doc.get_mut(k)?.board = Some(BoardItem::Stack { layout });
    }
    lay_out(doc, k)?;
    let count = stack_stickies(doc, k).len();
    Ok(json!({"id": k, "layout": layout.id(), "count": count}))
}

/// `columns` of `board.spreadStack`: a whole number from 1, else about as many as rows.
fn columns(cmd: &str, p: &Value, count: usize) -> Result<usize> {
    match num(p, "columns") {
        None => Ok((1..=count).find(|c| c * c >= count).unwrap_or(1)),
        Some(c) if c.is_finite() && c.fract() == 0.0 && (1.0..=STACK_MAX as f64).contains(&c) => Ok(c as usize),
        Some(_) => Err(bad(cmd, format!("`columns` is a whole number from 1 to {STACK_MAX}"))),
    }
}

/// Where each of `sizes` goes in a grid of `cols` columns, from the origin: columns as wide as the
/// widest sticky, rows as tall as their tallest, [`STICKY_GAP`] apart.
pub(super) fn grid(sizes: &[(f64, f64)], cols: usize) -> Vec<(f64, f64)> {
    let cell = sizes.iter().map(|s| s.0).fold(0.0, f64::max) + STICKY_GAP;
    let (mut out, mut y) = (Vec::with_capacity(sizes.len()), 0.0);
    for row in sizes.chunks(cols.max(1)) {
        let mut x = 0.0;
        for _ in row {
            out.push((x, y));
            x += cell;
        }
        y += row.iter().map(|s| s.1).fold(0.0, f64::max) + STICKY_GAP;
    }
    out
}

/// `board.spreadStack`: a stack's stickies laid out loose in a grid from where it was, the stack
/// gone, the stickies selected.
pub(super) fn spread_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.spreadStack";
    require(s, cmd)?;
    let k = stack_param(cmd, s, p)?;
    let cols = columns(cmd, p, stack_stickies(s.doc()?, k).len())?;
    // Only the stack's own layers go with it.
    evict_strays(s.doc_mut()?, k)?;
    let doc = s.doc()?;
    let stickies = stack_stickies(doc, k);
    let parent = doc.get(k)?.parent.ok_or_else(|| bad(cmd, "that stack has no parent"))?;
    let sizes: Vec<(f64, f64)> = stickies.iter().filter_map(|i| doc.node(*i)).map(|n| (n.width, n.height)).collect();
    let (world, index) = (doc.world_transform(k), doc.index_in_parent(k).unwrap_or(0));
    let doc = s.doc_mut()?;
    for (i, (&st, at)) in stickies.iter().zip(grid(&sizes, cols)).enumerate() {
        doc.reparent(st, parent, Some(index + 1 + i))?;
        doc.set_world_transform(st, world * Affine::translate(at))?;
    }
    doc.remove(k)?;
    s.set_selection(stickies.clone());
    Ok(json!({"ids": stickies, "columns": cols}))
}
