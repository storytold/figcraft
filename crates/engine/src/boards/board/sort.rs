//! Sort existing notes into labelled groups, keeping attachments beside their notes in paint order.
use std::collections::{BTreeMap, BTreeSet};

use figcraft_color::Paint;
use figcraft_doc::{BOARD_COLORS, BoardItem, Document, Node, NodeId, NodeKind, TextAlignH};
use figcraft_geom::{Affine, Rect};
use serde_json::{Value, json};

use super::items::add_text;
use super::stack::grid;
use super::{INK, Result, STICKY_GAP, Session, bad, req_string, req_targets, require};

const CMD: &str = "board.sort";

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Color(Option<String>),
    Author(String),
    Stamps(usize),
}

impl Key {
    fn label(&self) -> String {
        match self {
            Self::Color(c) => c.clone().unwrap_or_else(|| "No color".into()),
            Self::Author(a) if a.is_empty() => "No author".into(),
            Self::Author(a) => a.clone(),
            Self::Stamps(1) => "1 stamp".into(),
            Self::Stamps(n) => format!("{n} stamps"),
        }
    }
}

/// Positions and outer size for a nonempty, roughly square grid.
fn layout(sizes: &[(f64, f64)]) -> (Vec<(f64, f64)>, (f64, f64)) {
    let positions = grid(sizes, (sizes.len() as f64).sqrt().ceil() as usize);
    let size = positions.iter().zip(sizes).fold((0.0_f64, 0.0_f64), |(w, h), ((x, y), (cw, ch))| (w.max(x + cw), h.max(y + ch)));
    (positions, size)
}

fn move_to_group(doc: &mut Document, id: NodeId, group: NodeId, offset: Affine) -> Result<()> {
    let local = offset * doc.world_transform(id);
    doc.place(id, group, usize::MAX)?;
    doc.get_mut(id)?.transform = local;
    Ok(())
}

fn make_group(
    doc: &mut Document,
    section: NodeId,
    label: &str,
    notes: Vec<(NodeId, Rect)>,
    attachments: &mut BTreeMap<NodeId, Vec<NodeId>>,
) -> Result<(NodeId, (f64, f64))> {
    let cells: Vec<_> = notes.iter().map(|(_, r)| (r.width(), r.height())).collect();
    let (positions, (w, h)) = layout(&cells);
    let group = doc.create(section, NodeKind::Group, label, 0.0, 0.0, w, h)?;
    let heading = add_text(doc, group, label, 18.0, INK, TextAlignH::Left, w)?;
    let top = doc.get(heading)?.height + STICKY_GAP;
    for ((id, rect), (x, y)) in notes.into_iter().zip(positions) {
        // Translate the original world transform into the cell, retaining rotation and scale.
        let offset = Affine::translate((x - rect.x0, top + y - rect.y0));
        move_to_group(doc, id, group, offset)?;
        for a in attachments.remove(&id).unwrap_or_default() {
            if !doc.is_ancestor(id, a) {
                move_to_group(doc, a, group, offset)?;
            }
        }
    }
    doc.fit_to_children(group)?;
    Ok((group, doc.get(group)?.size()))
}

pub(super) fn sort_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    require(s, CMD)?;
    let by = req_string(CMD, p, "by")?;
    let name = match by.as_str() {
        "color" => "Stickies by color",
        "author" => "Stickies by author",
        "stamps" => "Stickies by stamp count",
        _ => return Err(bad(CMD, "by must be color, author or stamps")),
    };
    let mut ids = req_targets(CMD, s, p)?;
    if p.get("ids").is_none_or(Value::is_null) && p.get("id").is_none_or(Value::is_null) {
        // A marquee over stamped stickies selects their stamps too: those go with their stickies.
        let doc = s.doc()?;
        let stickies: BTreeSet<NodeId> =
            ids.iter().copied().filter(|id| doc.node(*id).is_some_and(|n| matches!(n.board, Some(BoardItem::Sticky { .. })))).collect();
        ids.retain(|id| !doc.node(*id).and_then(|n| n.board.as_ref()?.stuck_on()?).is_some_and(|on| stickies.contains(&on)));
    }
    let mut seen = BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    if ids.len() < 2 {
        return Err(bad(CMD, "sorting takes at least two stickies"));
    }

    let page = s.page()?;
    let doc = s.doc()?;
    let bounds = doc.bounds_of(&ids).ok_or_else(|| bad(CMD, "selection has no bounds"))?;
    let mut attachments = BTreeMap::<NodeId, Vec<NodeId>>::new();
    for n in doc.nodes() {
        if let Some(on) = n.board.as_ref().and_then(BoardItem::stuck_on).flatten().filter(|on| seen.contains(on)) {
            attachments.entry(on).or_default().push(n.id);
        }
    }
    let mut buckets = BTreeMap::<Key, Vec<(NodeId, Rect)>>::new();
    for id in ids {
        let n = doc.get(id)?;
        let Some(BoardItem::Sticky { author }) = &n.board else { return Err(bad(CMD, "only stickies can be sorted")) };
        if doc.page_of(id) != Some(page) || crate::components::owning_instance(doc, id).is_some() {
            return Err(bad(CMD, "stickies must be on the current page and outside component instances"));
        }
        let key = match by.as_str() {
            "color" => Key::Color(
                // The colour it shows: its topmost visible solid fill.
                n.fills
                    .iter()
                    .rev()
                    .filter(|f| f.visible)
                    .find_map(Paint::solid_color)
                    .map(|c| BOARD_COLORS.iter().find(|(_, color)| *color == c).map_or_else(|| c.to_css_hex(), |(name, _)| name.to_string())),
            ),
            "author" => Key::Author(author.clone()),
            _ => Key::Stamps(
                attachments
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter(|a| doc.node(**a).is_some_and(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))))
                    .count(),
            ),
        };
        // A cell takes the sticky with the badges overhanging it, so neighbours' badges don't overlap.
        let rect = attachments
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|a| doc.world_bounds(*a))
            .fold(doc.world_bounds(id).ok_or_else(|| bad(CMD, "sticky has no bounds"))?, |r, a| r.union(a));
        buckets.entry(key).or_default().push((id, rect));
    }

    let doc = s.doc_mut()?;
    let section = doc.alloc_id();
    let mut node = Node::new_section(section, name, 1.0, 1.0);
    node.transform = Affine::translate((bounds.x1 + STICKY_GAP, bounds.y0));
    doc.insert(node, page, None)?;
    let mut groups = Vec::new();
    let mut sizes = Vec::new();
    for (key, notes) in buckets {
        let (group, size) = make_group(doc, section, &key.label(), notes, &mut attachments)?;
        groups.push(group);
        sizes.push(size);
    }
    let (positions, (w, h)) = layout(&sizes);
    for (group, (x, y)) in groups.into_iter().zip(positions) {
        doc.get_mut(group)?.transform = Affine::translate((STICKY_GAP + x, STICKY_GAP + y));
    }
    let section_node = doc.get_mut(section)?;
    section_node.width = w + 2.0 * STICKY_GAP;
    section_node.height = h + 2.0 * STICKY_GAP;
    s.set_selection(vec![section]);
    Ok(json!({"id": section}))
}
