//! What a page only knows once its content is measured: which layers fill and which hug, items
//! that give way in a full row, equal heights, absolute parts, gradients. Widths come first (text
//! wraps by them), then heights, then the parts placed against finished boxes.
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{Document, GridTrack, HConstraint, LayoutMode, Node, NodeId, NodeKind, Sizing, TextAutoResize, VConstraint};
use figcraft_geom::Affine;
use figcraft_layout::{flow_children, grid_geometry, insets, layout_page};

use super::build::{Absolute, Follows, Made, PADDING_IGNORED, Padding, Whole};
use super::style::{Len, length};
use super::{assets, function, number, parts};
use crate::measure::TextMeasure;

/// Passes the widths may take: each settles at least one more level of nesting.
const MAX_PASSES: usize = 2 * super::dom::MAX_DEPTH;

/// Give `n` a size of its own along `axis` (0 across, 1 down).
pub(super) fn fix(n: &mut Node, axis: usize, v: f64) {
    let v = v.clamp(0.0, super::MAX_SIDE);
    if axis == 0 {
        n.width = v;
        n.child_layout.sizing_h = Sizing::Fixed;
    } else {
        n.height = v;
        n.child_layout.sizing_v = Sizing::Fixed;
    }
    if let NodeKind::Text(t) = &mut n.kind {
        t.auto_resize = if axis == 0 { TextAutoResize::Height } else { TextAutoResize::None };
        if let Some((_, h)) = figcraft_text::auto_size(n) {
            n.height = h;
        }
    }
}

fn sizing(n: &Node, axis: usize) -> Sizing {
    if axis == 0 { n.child_layout.sizing_h } else { n.child_layout.sizing_v }
}

fn set_sizing(doc: &mut Document, id: NodeId, axis: usize, s: Sizing) -> bool {
    let Some(n) = doc.node_mut(id).filter(|n| sizing(n, axis) != s) else { return false };
    if axis == 0 {
        n.child_layout.sizing_h = s;
        if let NodeKind::Text(t) = &mut n.kind {
            t.auto_resize = if s == Sizing::Hug { TextAutoResize::WidthAndHeight } else { TextAutoResize::Height };
        }
    } else {
        n.child_layout.sizing_v = s;
    }
    true
}

fn extent(doc: &Document, id: NodeId, axis: usize) -> f64 {
    doc.node(id).map_or(0.0, |n| if axis == 0 { n.width } else { n.height })
}

/// An auto layout frame as the passes see it.
struct Frame {
    mode: LayoutMode,
    wrap: bool,
    gap: f64,
    /// Room for the children across.
    inner: f64,
    hugs: [bool; 2],
    kids: Vec<NodeId>,
}

fn frame(doc: &Document, id: NodeId) -> Option<Frame> {
    let n = doc.node(id)?;
    let al = n.layout.as_ref()?;
    let (_, r, _, l) = insets(n, al);
    let gap = if al.main_align.is_auto_gap() { 0.0 } else { al.gap };
    let hugs = [sizing(n, 0) == Sizing::Hug, sizing(n, 1) == Sizing::Hug];
    Some(Frame { mode: al.mode, wrap: al.wrap, gap, inner: (n.width - l - r).max(0.0), hugs, kids: flow_children(doc, id) })
}

/// The narrowest `id` gets without breaking a word.
fn least_width(doc: &Document, made: &Made, id: NodeId, own: bool) -> f64 {
    let Some(n) = doc.node(id) else { return 0.0 };
    if let NodeKind::Text(t) = &n.kind {
        if made.nowrap.contains(&id) {
            return n.width;
        }
        let mut words: Vec<&str> = t.characters.split_whitespace().collect();
        words.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
        let width = |w: &str| {
            let mut one = (**t).clone();
            (one.characters, one.auto_resize) = (w.to_string(), TextAutoResize::WidthAndHeight);
            one.runs.clear();
            figcraft_text::layout_cached(&one, None, None).width.ceil()
        };
        return words.into_iter().take(4).map(width).fold(0.0, f64::max).min(n.width);
    }
    let Some((al, f)) = n.layout.as_ref().zip(frame(doc, id)).filter(|_| own || sizing(n, 0) != Sizing::Fixed) else { return n.width };
    if n.clip {
        return 0.0;
    }
    let (_, r, _, l) = insets(n, al);
    let kids = f.kids.iter().map(|k| least_width(doc, made, *k, false));
    let content = match f.mode {
        LayoutMode::Horizontal if !f.wrap => kids.sum::<f64>() + f.gap * f.kids.len().saturating_sub(1) as f64,
        LayoutMode::Grid => kids.fold(0.0, f64::max) * f64::from(al.grid_columns),
        _ => kids.fold(0.0, f64::max),
    };
    (content + l + r).min(n.width)
}

/// The items of a full row give way by their size, none below its longest word (CSS Flexbox §9.7).
fn give_way(doc: &mut Document, made: &Made, f: &Frame) -> bool {
    let gaps = f.gap * f.kids.len().saturating_sub(1) as f64;
    let fills = |id: &NodeId| doc.node(*id).is_some_and(|n| sizing(n, 0) == Sizing::Fill);
    let mut items: Vec<(NodeId, f64, f64)> =
        f.kids.iter().filter(|k| !fills(k)).map(|k| (*k, extent(doc, *k, 0), made.shrink.get(k).copied().unwrap_or(1.0).max(0.0))).collect();
    if items.iter().map(|i| i.1).sum::<f64>() + gaps <= f.inner + 0.5 {
        return false;
    }
    let least: Vec<f64> = items.iter().map(|i| least_width(doc, made, i.0, true)).collect();
    let before: Vec<f64> = items.iter().map(|i| i.1).collect();
    let mut open: Vec<usize> = (0..items.len()).filter(|i| items.get(*i).is_some_and(|i| i.2 > 0.0)).collect();
    while !open.is_empty() {
        let over = items.iter().map(|i| i.1).sum::<f64>() + gaps - f.inner;
        let weight: f64 = open.iter().filter_map(|i| Some(before.get(*i)? * items.get(*i)?.2)).sum();
        if over <= 0.01 || weight <= 0.0 {
            break;
        }
        let mut held = Vec::new();
        for i in &open {
            let (Some(item), Some(b), Some(min)) = (items.get_mut(*i), before.get(*i), least.get(*i)) else { continue };
            item.1 -= over * b * item.2 / weight;
            if item.1 <= *min {
                item.1 = *min;
                held.push(*i);
            }
        }
        if held.is_empty() {
            break;
        }
        open.retain(|i| !held.contains(i));
    }
    let given: Vec<(NodeId, f64)> = items.iter().zip(&before).filter(|(i, b)| *b - i.1 > 0.5).map(|(i, _)| (i.0, i.1)).collect();
    let alone = given.len() == 1 && items.len() == f.kids.len();
    for (id, w) in &given {
        if alone {
            set_sizing(doc, *id, 0, Sizing::Fill);
        } else if let Some(n) = doc.node_mut(*id) {
            fix(n, 0, *w);
        }
    }
    !given.is_empty()
}

/// Items that share a row in unequal parts (`flex: 2` beside `flex: 1`). `bases` keeps the widths
/// they had before they grew.
fn share(doc: &mut Document, made: &Made, f: &Frame, bases: &mut BTreeMap<NodeId, f64>) -> bool {
    let parts: Vec<(NodeId, (f64, bool))> = f.kids.iter().filter_map(|k| Some((*k, *made.shares.get(k)?))).collect();
    let total: f64 = parts.iter().map(|p| p.1.0).sum();
    if total <= 0.0 {
        return false;
    }
    // What is shared is the room beside their own widths; of items that grow from nothing that is
    // their padding (CSS: a zero flex basis is a content size).
    let pads = |id: NodeId| doc.node(id).and_then(|n| Some(insets(n, n.layout.as_ref()?))).map_or(0.0, |(_, r, _, l)| l + r);
    let parts: Vec<(NodeId, f64, f64)> = parts
        .into_iter()
        .map(|(id, (part, from_nothing))| (id, part, if from_nothing { pads(id) } else { *bases.entry(id).or_insert_with(|| extent(doc, id, 0)) }))
        .collect();
    let others: f64 = f.kids.iter().filter(|k| !made.shares.contains_key(k)).map(|k| extent(doc, *k, 0)).sum();
    let free = f.inner - others - parts.iter().map(|p| p.2).sum::<f64>() - f.gap * f.kids.len().saturating_sub(1) as f64;
    // Without free space the items give way instead ([`give_way`]).
    if free < 0.0 && parts.iter().any(|(id, ..)| bases.contains_key(id)) {
        return false;
    }
    let free = free.max(0.0);
    let mut changed = false;
    for (id, part, base) in parts {
        let w = base + free * part / total;
        if let Some(n) = doc.node_mut(id).filter(|n| (n.width - w).abs() > 0.01 || sizing(n, 0) != Sizing::Fixed) {
            fix(n, 0, w);
            changed = true;
        }
    }
    changed
}

/// Of the children that take a hugging frame's size, the largest keeps hugging and gives it.
fn largest_leads(doc: &mut Document, f: &Frame, wants: &BTreeSet<NodeId>, axis: usize) -> bool {
    let lead = f.kids.iter().copied().max_by(|a, b| extent(doc, *a, axis).total_cmp(&extent(doc, *b, axis)));
    let mut changed = false;
    for k in f.kids.iter().filter(|k| wants.contains(k) && Some(**k) != lead) {
        changed |= set_sizing(doc, *k, axis, Sizing::Fill);
    }
    changed
}

/// The borders of `n`, and its size inside them.
fn padding_box(n: &Node) -> ([f64; 4], [f64; 2]) {
    let border = if n.strokes.is_empty() { [0.0; 4] } else { n.stroke.sides.unwrap_or([n.stroke.weight; 4]) };
    (border, [n.width - border[1] - border[3], n.height - border[0] - border[2]])
}

/// The width of the cells each item of `grid` covers. As in CSS, percentages in the items'
/// paddings don't count for the columns, so no padding can widen the cell it refers to.
fn cells(doc: &mut Document, made: &Made, grid: NodeId) -> BTreeMap<NodeId, f64> {
    let mut least = Vec::new();
    for k in flow_children(doc, grid) {
        // The item, or the one in the frame with its margins.
        let inside = || doc.node(k).and_then(|n| made.padding.get(n.children.first()?)).filter(|p| p.holder == grid);
        let Some(p) = made.padding.get(&k).or_else(inside).filter(|p| p.content_box) else { continue };
        let Some(n) = doc.node_mut(k).filter(|n| n.child_layout.min_w.is_some()) else { continue };
        least.push((k, n.child_layout.min_w));
        let padding = (p.percent[1] + p.percent[3]) * p.used.unwrap_or(0.0) / 100.0;
        n.child_layout.min_w = n.child_layout.min_w.map(|w| (w - padding).max(0.0));
    }
    let found = grid_geometry(doc, grid).map(|g| g.cells.iter().map(|c| (c.id, g.cell_rect(c).width())).collect());
    for (k, min) in least {
        if let Some(n) = doc.node_mut(k) {
            n.child_layout.min_w = min;
        }
    }
    found.unwrap_or_default()
}

/// The columns of a grid that has some as wide as their content (`auto`).
struct Columns {
    tracks: Vec<GridTrack>,
    follows: Vec<Option<Follows>>,
    /// Per column: the widest and the narrowest its content gets.
    content: Vec<(f64, f64)>,
    /// Per column: the item as wide as the content, and whether some padding refers to the column.
    leads: Vec<(Option<NodeId>, bool)>,
    /// How wide the texts are that stay on one line.
    nowrap: BTreeMap<NodeId, f64>,
    /// The room inside the grid they were made for.
    inner: Option<f64>,
}

impl Columns {
    /// Measure the content while every item still hugs its own.
    fn new(doc: &Document, made: &Made, grid: NodeId, gap: f64) -> Option<Self> {
        let tracks = doc.node(grid)?.layout.as_ref()?.column_tracks.clone();
        let mut cells = grid_geometry(doc, grid)?.cells;
        let mut out = Self {
            content: vec![(0.0, 0.0); tracks.len()],
            leads: vec![(None, false); tracks.len()],
            follows: made.columns.get(&grid)?.clone(),
            nowrap: cells.iter().filter(|c| made.nowrap.contains(&c.id)).map(|c| (c.id, extent(doc, c.id, 0))).collect(),
            tracks,
            inner: None,
        };
        cells.sort_by_key(|c| c.column_span);
        for c in cells {
            let columns = c.column..c.column + c.column_span;
            let padded = doc.subtree(c.id).into_iter().any(|id| made.padding.get(&id).is_some_and(|p| p.holder == grid));
            let widest = extent(doc, c.id, 0);
            let floor = doc.node(c.id).and_then(|n| n.child_layout.min_w).unwrap_or(0.0);
            let narrowest = least_width(doc, made, c.id, false).max(floor);
            if c.column_span == 1 {
                let Some((content, lead)) = out.content.get_mut(c.column).zip(out.leads.get_mut(c.column)) else { continue };
                if lead.0.is_none() || widest > content.0 {
                    (content.0, lead.0) = (widest, Some(c.id));
                }
                content.1 = content.1.max(narrowest);
                lead.1 |= padded;
                continue;
            }
            // What an item over several columns needs more is shared by those that follow content.
            let spanned: Vec<GridTrack> = out.tracks.iter().skip(c.column).take(c.column_span).copied().collect();
            let count = spanned.iter().filter(|t| t.sizing == Sizing::Hug).count();
            if count == 0 || spanned.iter().any(|t| t.sizing == Sizing::Fill) {
                continue;
            }
            let set = spanned.iter().filter(|t| t.sizing == Sizing::Fixed).map(|t| t.value).sum::<f64>() + gap * (c.column_span - 1) as f64;
            let own = || columns.clone().filter(|i| out.tracks.get(*i).is_some_and(|t| t.sizing == Sizing::Hug));
            let have = own().filter_map(|i| out.content.get(i)).fold((0.0, 0.0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
            let more = ((widest - set - have.0).max(0.0) / count as f64, (narrowest - set - have.1).max(0.0) / count as f64);
            for i in own().collect::<Vec<_>>() {
                let Some((content, lead)) = out.content.get_mut(i).zip(out.leads.get_mut(i)) else { continue };
                *content = (content.0 + more.0, content.1 + more.1);
                if more.0 > 0.0 {
                    lead.0 = None;
                }
                lead.1 |= padded;
            }
        }
        Some(out)
    }

    /// The width of each column that follows its content, in a grid with `inner` px of room.
    fn fit(&self, inner: f64, gap: f64) -> Vec<Option<f64>> {
        let sizes = self.follows.iter().zip(&self.content).map(|(follows, (most, least))| {
            let least = least.min(*most);
            follows.map(|f| match f {
                Follows::Auto | Follows::AutoAtMost => (*most, least),
                Follows::Narrowest => (least, least),
                Follows::Widest => (*most, *most),
            })
        });
        let sizes: Vec<Option<(f64, f64)>> = sizes.collect();
        let set: f64 = self.tracks.iter().filter(|t| t.sizing == Sizing::Fixed).map(|t| t.value).sum();
        let room = (inner - set - gap * self.tracks.len().saturating_sub(1) as f64).max(0.0);
        let (widest, narrowest) = sizes.iter().flatten().fold((0.0, 0.0), |sum, c| (sum.0 + c.0, sum.1 + c.1));
        let part = if widest <= room { 1.0 } else { ((room - narrowest) / (widest - narrowest).max(1e-9)).clamp(0.0, 1.0) };
        // Without flexible columns the `auto` ones share what is left.
        let stretched = |f: &Option<Follows>| *f == Some(Follows::Auto);
        let flexible = self.tracks.iter().any(|t| t.sizing == Sizing::Fill);
        let count = if flexible { 0 } else { self.follows.iter().filter(|f| stretched(f)).count() };
        let more = if count == 0 { 0.0 } else { (room - widest).max(0.0) / count as f64 };
        let widths = sizes.iter().zip(&self.follows).map(|(size, follows)| {
            let (most, least) = (*size)?;
            Some(least + (most - least) * part + if stretched(follows) { more } else { 0.0 })
        });
        widths.collect()
    }
}

/// Size the columns of a grid that follow their content, and let its items fill their cells. The
/// widest item of a column that stays as wide as its content keeps hugging and gives it its width.
fn columns(doc: &mut Document, made: &Made, id: NodeId, f: &Frame, seen: &mut Seen) -> bool {
    if let Entry::Vacant(free) = seen.columns.entry(id) {
        let Some(new) = Columns::new(doc, made, id, f.gap) else { return false };
        free.insert(new);
    }
    let Some(columns) = seen.columns.get_mut(&id).filter(|c| c.inner.is_none_or(|w| (w - f.inner).abs() > 0.01)) else { return false };
    columns.inner = Some(f.inner);
    let widths = columns.fit(f.inner, f.gap);
    let set = |doc: &mut Document, tracks: Vec<GridTrack>| {
        if let Some(l) = doc.node_mut(id).and_then(|n| n.layout.as_mut()) {
            l.column_tracks = tracks;
        }
    };
    let fixed: Vec<GridTrack> = columns.tracks.iter().zip(&widths).map(|(t, w)| w.map_or(*t, GridTrack::fixed)).collect();
    set(doc, fixed.clone());
    let fills = || f.kids.iter().copied().filter(|k| made.fill[0].contains(k));
    for k in fills().filter(|k| !columns.nowrap.contains_key(k)) {
        set_sizing(doc, k, 0, Sizing::Fill);
    }
    let cells = cells(doc, made, id);
    for (k, own) in fills().filter_map(|k| Some((k, *columns.nowrap.get(&k)?))) {
        let fits = cells.get(&k).is_some_and(|cell| own <= cell + 0.01);
        set_sizing(doc, k, 0, if fits { Sizing::Fill } else { Sizing::Hug });
    }
    let mut tracks = fixed;
    for (((track, width), (lead, padded)), (most, _)) in tracks.iter_mut().zip(&widths).zip(&columns.leads).zip(&columns.content) {
        if let Some(lead) = lead.filter(|_| !padded && width.is_some_and(|w| (w - most).abs() < 0.01)) {
            *track = GridTrack::hug();
            if made.fill[0].contains(&lead) {
                set_sizing(doc, lead, 0, Sizing::Hug);
            }
        }
    }
    set(doc, tracks);
    true
}

/// The width the percentages in the padding `p` of `id` refer to, unless it depends on the content.
fn whole_width(doc: &Document, made: &Made, id: NodeId, p: &Padding, grids: &BTreeMap<NodeId, BTreeMap<NodeId, f64>>) -> Option<f64> {
    let holder = doc.node(p.holder)?;
    let inside = made.insides.get(&p.holder)?;
    if p.whole == Whole::PaddingBox {
        return Some(padding_box(holder).1[0].max(0.0));
    }
    if sizing(holder, 0) == Sizing::Hug {
        return None;
    }
    if p.whole == Whole::Content {
        let own = made.padding.get(&p.holder).map_or(0.0, |h| (h.percent[1] + h.percent[3]) * h.used.unwrap_or(0.0) / 100.0);
        return Some((holder.width - inside - own).max(0.0));
    }
    // The cell holds the item, or the frame with its margins.
    let mut top = doc.node(id)?;
    while top.parent != Some(p.holder) {
        top = doc.node(top.parent?)?;
    }
    grids.get(&p.holder)?.get(&top.id).copied()
}

/// Fit percentages in the padding of `id` to the width its container has now.
fn repad(doc: &mut Document, made: &mut Made, id: NodeId, seen: &mut Seen) -> bool {
    if let Some(grid) = made.padding.get(&id).filter(|p| p.whole == Whole::Cell).map(|p| p.holder)
        && let Entry::Vacant(free) = seen.grids.entry(grid)
    {
        free.insert(cells(doc, made, grid));
    }
    let Some(w) = made.padding.get(&id).and_then(|p| whole_width(doc, made, id, p, &seen.grids)) else { return false };
    let Some((p, n)) = made.padding.get_mut(&id).zip(doc.node_mut(id)) else { return false };
    let wider = w - p.used.unwrap_or(0.0);
    if wider.abs() <= 0.01 {
        p.used.get_or_insert(w);
        return false;
    }
    p.used = Some(w);
    let more = p.percent.map(|part| part * wider / 100.0);
    if let Some(l) = &mut n.layout {
        for (side, more) in l.padding.iter_mut().zip(more) {
            *side += more;
        }
    }
    let more = [more[1] + more[3], more[0] + more[2]];
    for (grown, more) in p.grown.iter_mut().zip(more) {
        *grown += more;
    }
    if !p.content_box {
        return true;
    }
    // Sizes in the style are those of the content: the box grows with its padding.
    if p.sized[0] && sizing(n, 0) == Sizing::Fixed {
        n.width = (n.width + more[0]).max(0.0);
        if let Some(base) = seen.bases.get_mut(&id) {
            *base += more[0];
        }
    }
    if p.sized[1] && sizing(n, 1) == Sizing::Fixed {
        n.height = (n.height + more[1]).max(0.0);
    }
    let (up, holder, wider) = (n.parent, p.holder, more[0]);
    let c = &mut n.child_layout;
    for (limit, more) in [(&mut c.min_w, more[0]), (&mut c.max_w, more[0]), (&mut c.min_h, more[1]), (&mut c.max_h, more[1])] {
        *limit = limit.map(|v| (v + more).max(0.0));
    }
    // In a grid the frame with its margins has the same least width ([`cells`]).
    if let Some(around) = up.filter(|up| p.whole == Whole::Cell && *up != holder).and_then(|up| doc.node_mut(up)) {
        around.child_layout.min_w = around.child_layout.min_w.map(|w| (w + wider).max(0.0));
    }
    true
}

/// What the passes over the widths remember.
#[derive(Default)]
struct Seen {
    /// Hugging frames whose largest child leads.
    led: BTreeSet<NodeId>,
    /// The widths items had before they shared their row's free space.
    bases: BTreeMap<NodeId, f64>,
    /// This pass's cells of grids whose items have percentages in their padding.
    grids: BTreeMap<NodeId, BTreeMap<NodeId, f64>>,
    /// Grids with columns that follow their content.
    columns: BTreeMap<NodeId, Columns>,
}

/// One frame's children across. `measured`: its own width is final for this pass.
fn widths_of(doc: &mut Document, made: &Made, id: NodeId, measured: bool, seen: &mut Seen) -> bool {
    let Some(f) = frame(doc, id) else { return false };
    if f.mode == LayoutMode::Grid && !f.hugs[0] && made.columns.contains_key(&id) {
        return measured && columns(doc, made, id, &f, seen);
    }
    let mut changed = false;
    if !f.hugs[0] {
        let cells = if f.mode == LayoutMode::Grid && f.kids.iter().any(|k| made.nowrap.contains(k)) { cells(doc, made, id) } else { BTreeMap::new() };
        for k in f.kids.iter().filter(|k| made.fill[0].contains(k) && !made.shares.contains_key(k)) {
            let room = cells.get(k).copied().unwrap_or(f.inner);
            let fits = !made.nowrap.contains(k) || (measured && extent(doc, *k, 0) <= room + 0.01);
            changed |= fits && set_sizing(doc, *k, 0, Sizing::Fill);
        }
    }
    if !measured || changed {
        return changed;
    }
    let row = f.mode == LayoutMode::Horizontal;
    if f.hugs[0] {
        return !row && seen.led.insert(id) && largest_leads(doc, &f, &made.fill[0], 0);
    }
    if row && !f.wrap {
        return share(doc, made, &f, &mut seen.bases) || give_way(doc, made, &f);
    }
    if f.mode == LayoutMode::Grid {
        return false;
    }
    // Content wider than its room takes the room and wraps.
    for k in &f.kids {
        let Some(n) = doc.node_mut(*k).filter(|n| sizing(n, 0) == Sizing::Hug && n.width > f.inner + 0.5) else { continue };
        if matches!(n.kind, NodeKind::Text(_)) {
            if !made.nowrap.contains(k) {
                n.child_layout.max_w = Some(f.inner);
                changed = true;
            }
        } else {
            changed |= set_sizing(doc, *k, 0, Sizing::Fill);
        }
    }
    changed
}

fn widths(doc: &mut Document, made: &mut Made, seen: &mut Seen) {
    for _ in 0..MAX_PASSES {
        layout_page(doc, made.root, &TextMeasure);
        seen.grids.clear();
        // Below a frame that changed, this pass's measurements no longer hold.
        let mut stale = BTreeSet::new();
        for id in doc.subtree(made.root) {
            let measured = !doc.node(id).and_then(|n| n.parent).is_some_and(|p| stale.contains(&p));
            let padded = measured && repad(doc, made, id, seen);
            if widths_of(doc, made, id, measured && !padded, seen) || padded || !measured {
                stale.insert(id);
            }
        }
        if stale.is_empty() {
            return;
        }
    }
}

/// Children side by side in a row that hugs them (a wrapped line, a grid's row) get the tallest
/// one's height as their least.
fn level_rows(doc: &mut Document, made: &mut Made, f: &Frame) {
    let top = |doc: &Document, k: NodeId| doc.node(k).map_or(0, |n| (n.transform.translation().y * 4.0).round() as i64);
    let spans = |doc: &Document, k: NodeId| doc.node(k).is_some_and(|n| n.child_layout.row_span() > 1);
    let mut rows = BTreeMap::<i64, f64>::new();
    for k in f.kids.iter().filter(|k| !spans(doc, **k)) {
        let tallest = rows.entry(top(doc, *k)).or_default();
        *tallest = tallest.max(extent(doc, *k, 1));
    }
    for k in &f.kids {
        if !made.fill[1].contains(k) || spans(doc, *k) {
            continue;
        }
        let least = rows.get(&top(doc, *k)).copied();
        if let Some(n) = doc.node_mut(*k).filter(|n| least.is_some_and(|l| l > n.height + 0.01) && n.child_layout.min_h.is_none()) {
            n.child_layout.min_h = least;
            made.leveled.insert(*k);
        }
    }
}

fn heights(doc: &mut Document, made: &mut Made) {
    let layers = doc.subtree(made.root);
    for id in &layers {
        if made.leveled.remove(id)
            && let Some(n) = doc.node_mut(*id)
        {
            n.child_layout.min_h = None;
        }
        if made.fill[1].contains(id) {
            set_sizing(doc, *id, 1, Sizing::Hug);
        }
    }
    layout_page(doc, made.root, &TextMeasure);
    for id in layers {
        let Some(mut f) = frame(doc, id).filter(|f| f.kids.iter().any(|k| made.fill[1].contains(k))) else { continue };
        // A column kept tall by its minimum has room for the items that grow.
        if f.hugs[1] && f.mode == LayoutMode::Vertical {
            let least = doc.node(id).and_then(|n| n.child_layout.min_h.filter(|m| n.height <= m + 0.01));
            if let Some((n, least)) = doc.node_mut(id).zip(least) {
                fix(n, 1, least);
                f.hugs[1] = false;
            }
        }
        match (f.hugs[1], f.mode) {
            (false, _) => {
                for k in f.kids.iter().filter(|k| made.fill[1].contains(k)) {
                    set_sizing(doc, *k, 1, Sizing::Fill);
                }
            }
            (true, LayoutMode::Horizontal) if !f.wrap => {
                largest_leads(doc, &f, &made.fill[1], 1);
            }
            (true, LayoutMode::Vertical) => {}
            (true, _) => level_rows(doc, made, &f),
        }
    }
    layout_page(doc, made.root, &TextMeasure);
}

/// `transform` about the middle of a `w` × `h` box.
fn transform(value: &str, (w, h): (f64, f64)) -> Option<Affine> {
    let mut out = Affine::IDENTITY;
    for op in parts(value, b' ').filter(|v| *v != "none") {
        let (name, _) = op.split_once('(')?;
        let args: Vec<&str> = parts(function(op, name)?, b',').collect();
        let len = |i: usize, whole: f64| args.get(i).map_or(Some(0.0), |a| length(a)?.of(Some(whole)));
        out *= match name {
            "translate" => Affine::translate((len(0, w)?, len(1, h)?)),
            "translatex" => Affine::translate((len(0, w)?, 0.0)),
            "translatey" => Affine::translate((0.0, len(0, h)?)),
            "rotate" => {
                let a = args.first()?;
                let turn = a.strip_suffix("turn").and_then(number).map(|t| t * 360.0);
                Affine::rotate(turn.or_else(|| number(a.strip_suffix("deg").unwrap_or(a)))?.to_radians())
            }
            _ => return None,
        };
    }
    Some(Affine::translate((w / 2.0, h / 2.0)) * out * Affine::translate((-w / 2.0, -h / 2.0)))
}

/// Size and place one absolute part; whether its size changed, so its content is laid out again.
fn place(doc: &mut Document, made: &mut Made, a: &Absolute) -> bool {
    let Some(within) = doc.node(a.within) else { return false };
    let (border, room) = padding_box(within);
    let grown = made.padding.get(&a.node).filter(|p| p.content_box).map_or([0.0; 2], |p| p.grown);
    let Some(n) = doc.node(a.node) else { return false };
    let now = [n.width, n.height];
    let ends = [(a.inset[3], a.inset[1]), (a.inset[0], a.inset[2])];
    let is_layer_of_boxes = n.layout.is_some() || n.kind.text().is_some();
    let mut changed = false;
    for axis in 0..2 {
        let whole = Some(room[axis]);
        let edge = |l: Option<Len>| l.and_then(|l| l.of(whole));
        let (start, end) = (edge(ends[axis].0), edge(ends[axis].1));
        let margins = if axis == 0 { a.margin[3] + a.margin[1] } else { a.margin[0] + a.margin[2] };
        let want = match (a.size[axis], start, end) {
            (Some(l), ..) => l.of(whole).map(|v| v + a.around[axis] + grown[axis]),
            (None, Some(s), Some(e)) if is_layer_of_boxes => Some(room[axis] - s - e - margins),
            // As wide as its content, but no wider than the room beside its edge.
            (None, s, e) if axis == 0 && is_layer_of_boxes && !made.nowrap.contains(&a.node) => {
                Some(room[0] - s.or(e).unwrap_or(0.0) - margins).filter(|w| *w > 0.0 && now[0] > w + 0.5)
            }
            _ => None,
        };
        if let Some(v) = want.map(|v| v.max(0.0)).filter(|v| (v - now[axis]).abs() > 0.01) {
            let (w, h) = if axis == 0 { (v, now[1]) } else { (extent(doc, a.node, 0), v) };
            let _ = crate::cmd::props::resize_node(doc, a.node, w, h);
            if let Some(n) = doc.node_mut(a.node) {
                fix(n, axis, v);
            }
            changed = true;
        }
    }
    let (w, h) = (extent(doc, a.node, 0), extent(doc, a.node, 1));
    let at = |start: Option<Len>, end: Option<Len>, whole: f64, size: f64, margins: [f64; 2]| match (
        start.and_then(|l| l.of(Some(whole))),
        end.and_then(|l| l.of(Some(whole))),
    ) {
        (Some(s), _) => s + margins[0],
        (None, Some(e)) => whole - e - size - margins[1],
        _ => margins[0],
    };
    let x = border[3] + at(ends[0].0, ends[0].1, room[0], w, [a.margin[3], a.margin[1]]);
    let y = border[0] + at(ends[1].0, ends[1].1, room[1], h, [a.margin[0], a.margin[2]]);
    let turned = transform(&a.transform, (w, h)).unwrap_or_else(|| {
        made.notes.add(&format!("`transform: {}` is not supported", a.transform), &a.who);
        Affine::IDENTITY
    });
    if let Some(n) = doc.node_mut(a.node) {
        n.transform = Affine::translate((x, y)) * turned;
        n.constraints.horizontal = match ends[0] {
            (Some(_), Some(_)) => HConstraint::LeftRight,
            (None, Some(_)) => HConstraint::Right,
            _ => HConstraint::Left,
        };
        n.constraints.vertical = match ends[1] {
            (Some(_), Some(_)) => VConstraint::TopBottom,
            (None, Some(_)) => VConstraint::Bottom,
            _ => VConstraint::Top,
        };
    }
    changed
}

/// Put each absolute part among its container's children where CSS paints it: under everything
/// for a negative z-index, else above what isn't positioned, by z-index and place in the page.
fn stack(doc: &mut Document, made: &Made) {
    let key = |id: &NodeId| made.paint_order.get(id).copied().unwrap_or_default();
    let containers: BTreeSet<NodeId> = made.absolute.iter().map(|a| a.within).collect();
    for within in containers {
        let children = doc.node(within).map(|n| n.children.clone()).unwrap_or_default();
        let is_loose = |id: &NodeId| doc.node(*id).is_some_and(|n| n.child_layout.absolute);
        let (mut loose, mut order): (Vec<NodeId>, Vec<NodeId>) = children.into_iter().partition(is_loose);
        loose.sort_by_key(|id| (key(id).1, key(id).2));
        for id in loose {
            let (_, z, el) = key(&id);
            let above = |other: &NodeId| {
                let (positioned, oz, oel) = key(other);
                if z < 0 { !positioned || oz > z } else { positioned && (oz, oel) > (z, el) }
            };
            let at = order.iter().position(above).unwrap_or(order.len());
            order.insert(at, id);
        }
        for (i, id) in order.into_iter().enumerate() {
            let _ = doc.reparent(id, within, Some(i));
        }
    }
}

pub(super) fn settle(doc: &mut Document, made: &mut Made) {
    stack(doc, made);
    // Containers before the parts inside them.
    let mut absolute = std::mem::take(&mut made.absolute);
    absolute.sort_by_key(|a| doc.ancestors(a.node).len());
    let mut seen = Seen::default();
    for _ in 0..4 {
        widths(doc, made, &mut seen);
        heights(doc, made);
        let changed = absolute.iter().fold(false, |changed, a| place(doc, made, a) | changed);
        if !changed {
            break;
        }
    }
    for p in made.padding.values().filter(|p| p.used.is_none()) {
        made.notes.add(PADDING_IGNORED, &p.who);
    }
    for (id, radii) in std::mem::take(&mut made.radii) {
        if let Some(n) = doc.node_mut(id) {
            let side = n.width.min(n.height);
            n.corners.radii = radii.map(|r| r.of(Some(side)).unwrap_or(0.0).max(0.0));
        }
    }
    for (id, images, fit, who) in std::mem::take(&mut made.backgrounds) {
        let size = (extent(doc, id, 0), extent(doc, id, 1));
        let fills = assets::backgrounds(&images, fit.as_deref(), size, doc, &mut made.pictures, (&mut made.notes, &who));
        if let Some(n) = doc.node_mut(id) {
            n.fills.extend(fills);
        }
    }
}
