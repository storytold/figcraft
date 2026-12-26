//! Snapping and smart guides: while moving or resizing, edges and centres snap to nearby layers'
//! edges/centres, the parent frame, layout grid columns and ruler guides (the page's and the
//! top-level frame's); the matches come back as
//! guide lines (with spacing labels) for the canvas to draw in red. Vector points also snap to
//! other points (see `vectoredit::snap`); landing on one shows a marker (a zero-length guide).

use std::collections::HashMap;

use figcraft_doc::{BoardItem, Document, HConstraint, Node, NodeId, NodeKind, VConstraint};
use figcraft_geom::{Affine, Point, Rect, Vec2, transform_rect_bbox};
use serde::Serialize;

use crate::guides;
use crate::tools::UNMEASURED_SNAP_PX;

/// Whether `n` lands on whole pixels when dragged whatever Snap to pixel grid says: frames,
/// sections, components, component sets and instances. Figma's help: they "always snap to the
/// pixel grid, even if Snap to pixel grid is disabled". Other layers follow the setting.
pub fn always_on_pixels(n: &Node) -> bool {
    n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. })
}

/// Put `id`'s position in its parent on whole pixels when its axes are its parent's: returns
/// whether it moved. A layer turned off its parent's axes keeps its position.
pub fn settle_on_pixels(doc: &mut Document, id: NodeId) -> crate::Result<bool> {
    let n = doc.get_mut(id)?;
    let [a, b, c, d, e, f] = n.transform.as_coeffs();
    if !guides::axis_aligned(n.transform) || (e.round() == e && f.round() == f) {
        return Ok(false);
    }
    n.transform = Affine::new([a, b, c, d, e.round(), f.round()]);
    Ok(true)
}

/// A guide line to draw: from (x0, y0) to (x1, y1) in page coordinates, with an optional label
/// (a distance) at its middle; `dashed` marks a measurement's extension line.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Guide {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub label: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dashed: bool,
}

impl Guide {
    /// A plain line from `a` to `b` (a marker when they are the same point).
    pub fn new(a: Point, b: Point) -> Self {
        Self { x0: a.x, y0: a.y, x1: b.x, y1: b.y, label: None, dashed: false }
    }
}

/// A line to snap: its position on one axis and the span it covers on the other (x, y0, y1 for a
/// vertical line; y, x0, x1 for a horizontal one).
pub type Span = (f64, f64, f64);

/// Snap candidates gathered once at the start of a gesture.
#[derive(Clone, Debug, Default)]
pub struct Targets {
    /// Vertical lines (x) with the y-span of the rect they came from.
    pub xs: Vec<Span>,
    /// Horizontal lines (y) with the x-span.
    pub ys: Vec<Span>,
    /// Sibling boxes (for spacing labels).
    pub boxes: Vec<Rect>,
    /// Points to land on exactly (see [`Targets::add_point`]).
    pub points: Vec<Point>,
    /// Page ← snap space. The lines above are in snap space: the page's, or the moving layers'
    /// parent frame's own when it is rotated, so that its edges, layout grids and guides (and the
    /// siblings turned with it) run along the snap axes.
    pub space: Affine,
    /// The moving layers' box in snap space when gathered.
    pub moving: Option<Rect>,
    /// Page outlines of the originals used for snapping and measuring during a copy drag.
    pub moving_corners: Vec<(NodeId, [Point; 4])>,
    /// What each layer added above, with its corners on the page: a turned layer's box reaches past
    /// its corners, so [`Targets::in_view`] tells by these whether the layer shows.
    pub outlines: Vec<Outline>,
}

/// One layer's share of [`Targets`]: the lines of its box `rect` (snap space) along x and along y,
/// and the box itself among the spacing boxes, each when set; `corners` are its corners on the page.
#[derive(Clone, Copy, Debug)]
pub struct Outline {
    pub rect: Rect,
    pub corners: [Point; 4],
    pub xs: bool,
    pub ys: bool,
    pub boxed: bool,
}

/// Which of a box's sides along one axis stay put while it is resized: its start, its centre and
/// its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub start: bool,
    pub centre: bool,
    pub end: bool,
}

/// A gap along a row: from, to, and where across it is drawn.
type Gap = (f64, f64, f64);

impl Targets {
    /// Gather snap lines from the siblings of `moving` (and the parent frame), page guides and
    /// layout grids, excluding the moving nodes and their descendants. Inside a rotated frame they
    /// are gathered in its space.
    pub fn gather(doc: &Document, page: NodeId, moving: &[NodeId]) -> Targets {
        Self::gather_inside(doc, page, parent_of(doc, page, moving), moving)
    }

    /// [`Self::gather`] for resizing `resized`: one frame or section resized on its own also snaps
    /// to the layers in it, so its edges can be fitted to its content (#3047). `held` says which of
    /// its sides stay put along x and y; a layer's lines on an axis count only when its constraint
    /// keeps it where it is there (in a section everything stays). A frame turned or flipped
    /// against the snap axes, and the layers auto layout places, add none.
    pub fn gather_for_resize(doc: &Document, page: NodeId, resized: &[NodeId], held: [Held; 2]) -> Targets {
        let mut t = Self::gather(doc, page, resized);
        let to = t.space.inverse();
        let Some(n) = (match resized {
            [id] => doc.node(*id).filter(|n| always_on_pixels(n)),
            _ => None,
        }) else {
            return t;
        };
        let [a, b, c, d, _, _] = (to * doc.world_transform(n.id)).as_coeffs();
        if b.abs() > 1e-9 || c.abs() > 1e-9 || a <= 0.0 || d <= 0.0 {
            return t;
        }
        let section = matches!(n.kind, NodeKind::Section { .. });
        for k in n.children.iter().filter_map(|c| doc.node(*c)).filter(|k| k.visible && (n.layout.is_none() || k.child_layout.absolute)) {
            let r = transform_rect_bbox(to * doc.world_transform(k.id), k.local_rect());
            if !r.is_finite() {
                continue;
            }
            let stays_x = section
                || match k.constraints.horizontal {
                    HConstraint::Left => held[0].start,
                    HConstraint::Right => held[0].end,
                    HConstraint::Center => held[0].centre,
                    HConstraint::LeftRight | HConstraint::Scale => held[0].start && held[0].end,
                };
            let stays_y = section
                || match k.constraints.vertical {
                    VConstraint::Top => held[1].start,
                    VConstraint::Bottom => held[1].end,
                    VConstraint::Center => held[1].centre,
                    VConstraint::TopBottom | VConstraint::Scale => held[1].start && held[1].end,
                };
            let (xs, ys) = box_lines(r);
            if stays_x {
                t.xs.extend(xs);
            }
            if stays_y {
                t.ys.extend(ys);
            }
            let corners = corners(k.local_rect()).map(|p| doc.world_transform(k.id) * p);
            t.outlines.push(Outline { rect: r, corners, xs: stays_x, ys: stays_y, boxed: false });
        }
        t
    }

    /// [`Self::gather`] for layers in `parent` (a layer being drawn there has no node yet).
    pub fn gather_inside(doc: &Document, page: NodeId, parent: NodeId, moving: &[NodeId]) -> Targets {
        let xf = doc.world_transform(parent);
        let space = if parent != page && !guides::axis_aligned(xf) { xf } else { Affine::IDENTITY };
        Self::gather_at(doc, page, parent, moving, space)
    }

    /// [`Self::gather`] in snap space `space` (page ← snap space; the page's is the identity).
    /// Lines that don't run along its axes are left out.
    pub fn gather_in(doc: &Document, page: NodeId, moving: &[NodeId], space: Affine) -> Targets {
        Self::gather_at(doc, page, parent_of(doc, page, moving), moving, space)
    }

    fn gather_at(doc: &Document, page: NodeId, parent: NodeId, moving: &[NodeId], space: Affine) -> Targets {
        let to = space.inverse();
        // A layer's box in snap space.
        let bbox = |id: NodeId| doc.node(id).map(|n| transform_rect_bbox(to * doc.world_transform(id), n.local_rect())).filter(|b| b.is_finite());
        let page_corners = |id, rect| {
            let m = doc.world_transform(id);
            corners(rect).map(|p| m * p)
        };
        let mut t = Targets {
            space,
            moving: moving.iter().filter_map(|m| bbox(*m)).reduce(|a, b| a.union(b)),
            moving_corners: moving.iter().filter_map(|&id| doc.node(id).map(|n| (id, page_corners(id, n.local_rect())))).collect(),
            ..Default::default()
        };
        // The parent frame's own box (and its layout grids).
        if parent != page
            && let Some(b) = bbox(parent)
        {
            for x in [b.x0, b.center().x, b.x1] {
                t.xs.push((x, b.y0, b.y1));
            }
            for y in [b.y0, b.center().y, b.y1] {
                t.ys.push((y, b.x0, b.x1));
            }
            let (gx, gy) = figcraft_layout::grid_snap_lines_in(doc, parent, to * doc.world_transform(parent));
            for x in gx {
                t.xs.push((x, b.y0, b.y1));
            }
            for y in gy {
                t.ys.push((y, b.x0, b.x1));
            }
        }
        // Siblings and, at the top level, all top-level layers. A board connector joined to a
        // moving layer, or to one inside it (a section carries its stickies), re-routes with it, as
        // does its label: no snapping to where its own route starts (#1916).
        let carried = |e: NodeId| moving.contains(&e) || doc.ancestors(e).iter().any(|a| moving.contains(a));
        let follows = |id: NodeId| match doc.node(id).and_then(|n| n.board.as_ref()) {
            Some(BoardItem::Connector(k)) => [k.from.node(), k.to.node()].into_iter().flatten().any(carried),
            _ => false,
        };
        if let Some(p) = doc.node(parent) {
            for c in &p.children {
                let Some(n) = doc.node(*c).filter(|n| n.visible) else { continue };
                let joined = match n.board.as_ref() {
                    Some(BoardItem::Connector(_)) => follows(*c),
                    Some(BoardItem::Label { connector }) => follows(*connector),
                    _ => false,
                };
                if moving.contains(c) || joined {
                    continue;
                }
                if let Some(b) = bbox(*c) {
                    t.add_box(b);
                    t.outlines.push(Outline { rect: b, corners: page_corners(*c, n.local_rect()), xs: true, ys: true, boxed: true });
                }
            }
        }
        // The guides of `owner` mapped into snap space by `m`, across `span` (the owner's box
        // there; None: everywhere).
        let lines = |owner: NodeId, m: Affine, span: Option<Rect>, t: &mut Targets| {
            for g in doc.node(owner).map(|n| n.guides()).unwrap_or_default() {
                match (guides::line_in(m, g.vertical, g.offset), span) {
                    (Some((true, x)), Some(b)) => t.xs.push((x, b.y0, b.y1)),
                    (Some((false, y)), Some(b)) => t.ys.push((y, b.x0, b.x1)),
                    (Some((true, x)), None) => t.xs.push((x, -1e7, 1e7)),
                    (Some((false, y)), None) => t.ys.push((y, -1e7, 1e7)),
                    (None, _) => {}
                }
            }
        };
        lines(page, to, None, &mut t);
        // The guides of the top-level frame the moving layers are in, across it.
        if let Some(f) = doc.top_level_frame(parent)
            && let Some(b) = bbox(f)
        {
            lines(f, to * doc.world_transform(f), Some(b), &mut t);
        }
        t
    }

    /// Snap lines for a guide on `owner` (a page or a top-level frame): a page's top-level layers,
    /// or a frame's own box, layout grids and descendants, in the owner's own space so a rotated
    /// frame's guide snaps along its axes.
    pub fn gather_for_guide(doc: &Document, page: NodeId, owner: NodeId) -> Targets {
        let space = if owner == page { Affine::IDENTITY } else { doc.world_transform(owner) };
        let to = space.inverse();
        let bbox = |id: NodeId| doc.node(id).map(|n| transform_rect_bbox(to * doc.world_transform(id), n.local_rect())).filter(|b| b.is_finite());
        let mut t = Targets { space, ..Default::default() };
        if owner == page {
            if let Some(p) = doc.node(page) {
                for c in &p.children {
                    if doc.node(*c).is_some_and(|n| n.visible)
                        && let Some(b) = bbox(*c)
                    {
                        t.add_box(b);
                    }
                }
            }
            return t;
        }
        // The frame's own box and its layout grids.
        if let Some(b) = bbox(owner) {
            t.add_box(b);
            let (gx, gy) = figcraft_layout::grid_snap_lines_in(doc, owner, to * doc.world_transform(owner));
            for x in gx {
                t.xs.push((x, b.y0, b.y1));
            }
            for y in gy {
                t.ys.push((y, b.x0, b.x1));
            }
        }
        // Everything in the frame. Nested layers count, so a guide over a group reaches its parts; a
        // hidden layer hides its whole branch, so a visible child of a hidden group isn't a target.
        let mut stack: Vec<(NodeId, bool)> = doc.node(owner).map(|n| n.children.iter().rev().map(|c| (*c, true)).collect()).unwrap_or_default();
        let mut seen = 0;
        while let Some((id, visible)) = stack.pop() {
            seen += 1;
            if seen > 5_000_000 {
                break;
            }
            let Some(n) = doc.node(id) else { continue };
            let visible = visible && n.visible;
            if visible && let Some(b) = bbox(id) {
                t.add_box(b);
            }
            stack.extend(n.children.iter().rev().map(|c| (*c, visible)));
        }
        t
    }

    /// A box to snap to (in snap space): its edges and centre lines, and equal spacing with it.
    pub fn add_box(&mut self, r: Rect) {
        let (xs, ys) = box_lines(r);
        self.xs.extend(xs);
        self.ys.extend(ys);
        self.boxes.push(r);
    }

    /// Take back what [`Targets::add_box`] added for `r`.
    pub fn remove_box(&mut self, r: Rect) {
        let take = |v: &mut Vec<Span>, s: Span| {
            if let Some(i) = v.iter().rposition(|x| *x == s) {
                v.remove(i);
            }
        };
        let (xs, ys) = box_lines(r);
        for s in xs {
            take(&mut self.xs, s);
        }
        for s in ys {
            take(&mut self.ys, s);
        }
        if let Some(i) = self.boxes.iter().rposition(|b| *b == r) {
            self.boxes.remove(i);
        }
    }

    pub fn offscreen_originals(&self, view: Rect) -> impl Iterator<Item = NodeId> + '_ {
        self.moving_corners.iter().filter(move |(_, q)| !quad_meets(q, view)).map(|(id, _)| *id)
    }

    /// A point to snap onto (a vector point, a segment midpoint): lines through it on both axes,
    /// and a marker when a moving point lands on it.
    pub fn add_point(&mut self, p: Point) {
        self.xs.push((p.x, p.y, p.y));
        self.ys.push((p.y, p.x, p.x));
        self.points.push(p);
    }

    /// These targets cut down to what shows in `view` (a page rectangle: the visible canvas): the
    /// lines that cross it, the boxes that overlap it and the points in it. A layer scrolled out of
    /// sight offers no snapping, so nothing pulls toward what can't be seen (#3770).
    pub fn in_view(&self, view: Rect) -> Targets {
        self.in_view_for_move(view, false)
    }

    pub(crate) fn in_view_for_move(&self, view: Rect, duplicate: bool) -> Targets {
        let to = self.space.inverse();
        let v = transform_rect_bbox(to, view);
        if !v.is_finite() {
            let mut targets = self.clone();
            if duplicate && let Some(b) = self.moving {
                targets.add_box(b);
            }
            return targets;
        }
        // The moving box includes the entire selection. Its stationary snap target only spans
        // originals that show, recomputed in snap space as the canvas pans.
        let originals = if duplicate {
            figcraft_geom::points_bounds(self.moving_corners.iter().filter(|(_, q)| quad_meets(q, view)).flat_map(|(_, q)| q.map(|p| to * p)))
        } else {
            None
        };
        let original_lines = originals.map(box_lines);
        let overlaps = |a: Rect, b: Rect| a.x0 <= b.x1 && a.x1 >= b.x0 && a.y0 <= b.y1 && a.y1 >= b.y0;
        // For a rotated frame, overlap must hold on the page axes as well as the frame axes.
        let visible = |b| overlaps(b, v) && (self.space == Affine::IDENTITY || overlaps(transform_rect_bbox(self.space, b), view));
        // A layer whose outline misses the view takes its lines with it, whatever its box reaches:
        // counted by value (0: x line, 1: y line, 2: box) and dropped once each in the same pass.
        let mut hidden: HashMap<(u8, [u64; 4]), usize> = HashMap::new();
        let mut hide = |k: u8, v: [f64; 4]| *hidden.entry((k, v.map(f64::to_bits))).or_default() += 1;
        for o in self.outlines.iter().filter(|o| !quad_meets(&o.corners, view)) {
            let (xs, ys) = box_lines(o.rect);
            for ((k, on), lines) in [((0, o.xs), xs), ((1, o.ys), ys)] {
                lines.into_iter().filter(|_| on).for_each(|(p, a, b)| hide(k, [p, a, b, 0.0]));
            }
            if o.boxed {
                hide(2, [o.rect.x0, o.rect.y0, o.rect.x1, o.rect.y1]);
            }
        }
        let mut shown = |k: u8, v: [f64; 4]| match hidden.get_mut(&(k, v.map(f64::to_bits))) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        };
        let xs = self.xs.iter().chain(original_lines.iter().flat_map(|(xs, _)| xs));
        let ys = self.ys.iter().chain(original_lines.iter().flat_map(|(_, ys)| ys));
        Targets {
            xs: xs.copied().filter(|&(x, a, b)| visible(Rect::new(x, a, x, b)) && shown(0, [x, a, b, 0.0])).collect(),
            ys: ys.copied().filter(|&(y, a, b)| visible(Rect::new(a, y, b, y)) && shown(1, [y, a, b, 0.0])).collect(),
            boxes: self.boxes.iter().copied().chain(originals).filter(|&b| visible(b) && shown(2, [b.x0, b.y0, b.x1, b.y1])).collect(),
            points: self.points.iter().copied().filter(|&p| visible(Rect::from_points(p, p))).collect(),
            space: self.space,
            moving: self.moving,
            moving_corners: Vec::new(),
            outlines: Vec::new(),
        }
    }

    /// Snap a moving box `r` given in snap space: returns the correction (a page vector) and the
    /// guides to draw.
    pub fn snap_rect(&self, r: Rect, threshold: f64) -> (f64, f64, Vec<Guide>) {
        let (xs, ys) = rect_spans(r);
        let (dx, dy, guides) = self.snap_spans(&xs, &ys, threshold);
        let d = self.to_page_vec(Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0)));
        (d.x, d.y, self.to_page(guides))
    }

    /// Snap the moving layers moved by page vector `d`: the correction to add to it (a page
    /// vector) and the guides to draw. Besides lines, the box snaps to equal spacing with the
    /// layers beside it (whichever is nearer on each axis), and equal gaps show labelled.
    pub fn snap_move(&self, d: Vec2, threshold: f64) -> (Vec2, Vec<Guide>) {
        self.move_alignment(d, Some(threshold), false, None)
    }

    /// [`Self::snap_move`] with easing and the pixel grid. Snapping to layers (`threshold`;
    /// `None`: off) is worked out where the pointer put the box, so a large grid cell never takes it
    /// out of reach of a layer nearby or into reach of one far off. With `ease`, in the outer half
    /// of the range the box is only pulled part of the way, more the nearer it gets, so it eases
    /// into alignment instead of jumping, and lets go without a jump either (#3770). `grid` (the
    /// grid's cell; `None`: off) puts the box's origin, in snap space, on the nearest multiple of it
    /// on the axes nothing snapped, and with `ease` on those not fully pulled, short of the target
    /// (one that reaches it lands on it).
    pub(crate) fn move_alignment(&self, d: Vec2, threshold: Option<f64>, ease: bool, grid: Option<f64>) -> (Vec2, Vec<Guide>) {
        let Some(b) = self.moving else { return (Vec2::ZERO, Vec::new()) };
        let r = b + self.to_space_vec(d);
        let (mut dx, mut dy) = (None, None);
        if let Some(threshold) = threshold {
            let (xs, ys) = rect_spans(r);
            (dx, dy, _) = self.snap_spans(&xs, &ys, threshold);
            for (horizontal, slot) in [(true, &mut dx), (false, &mut dy)] {
                if let Some(e) = self.equal_spacing(r, threshold, horizontal)
                    && slot.is_none_or(|v| e.abs() < v.abs())
                {
                    *slot = Some(e);
                }
            }
        }
        let on_grid = |o: f64| grid.map_or(o, |k| crate::view_state::round_to(o, k));
        // Full strength in the inner half of the range, fading to none at its edge; each axis apart
        // (`o`: the box's origin on it before the pull).
        let ease_axis = |v: Option<f64>, o: f64| match v {
            None => on_grid(o) - o,
            Some(v) if !ease => v,
            Some(v) => {
                let range = threshold.unwrap_or(0.0);
                let s = if range > 0.0 { (2.0 * (1.0 - v.abs() / range)).clamp(0.0, 1.0) } else { 1.0 };
                let e = if grid.is_some() && s < 1.0 { on_grid(o + v * s) - o } else { v * s };
                if v * (v - e) <= 0.0 { v } else { e }
            }
        };
        let eased = Vec2::new(ease_axis(dx, r.x0), ease_axis(dy, r.y0));
        let at = r + eased;
        let mut guides = Vec::new();
        if threshold.is_some() {
            guides = self.guides_for(at);
            guides.extend(self.spacing_guides(at, true));
            guides.extend(self.spacing_guides(at, false));
        }
        (self.to_page_vec(eased), self.to_page(guides))
    }

    /// The ways `r` can be spaced equally in its row (`horizontal`) or column, worked out as a row
    /// (a column's boxes are transposed): centred between its nearest neighbours, as far after the
    /// one before it as that one is from the next, or as far before the one after it. Each: how far
    /// `r` would move along the row, and the two gaps (from, to, across) that are equal then.
    fn spacings(&self, r: Rect, horizontal: bool) -> Vec<(f64, [Gap; 2])> {
        let t = |b: Rect| if horizontal { b } else { Rect::new(b.y0, b.x0, b.y1, b.x1) };
        let r = t(r);
        let row = self.boxes.iter().map(|b| t(*b)).filter(|b| b.y0 < r.y1 && b.y1 > r.y0);
        let (mut before, mut after): (Vec<Rect>, Vec<Rect>) = row.partition(|b| b.center().x < r.center().x);
        before.sort_by(|a, b| b.x1.total_cmp(&a.x1));
        after.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        // Across the middle of what two boxes share.
        let mid = |a: &Rect, b: &Rect| (a.y0.max(b.y0) + a.y1.min(b.y1)) / 2.0;
        let w = r.width();
        let mut out = Vec::new();
        if let (Some(l), Some(n)) = (before.first(), after.first())
            && n.x0 - l.x1 > w
        {
            let x0 = (l.x1 + n.x0 - w) / 2.0;
            out.push((x0, [(l.x1, x0, mid(l, &r)), (x0 + w, n.x0, mid(&r, n))]));
        }
        if let (Some(l), Some(l2)) = (before.first(), before.get(1))
            && l.x0 > l2.x1
        {
            let x0 = l.x1 + (l.x0 - l2.x1);
            out.push((x0, [(l2.x1, l.x0, mid(l2, l)), (l.x1, x0, mid(l, &r))]));
        }
        if let (Some(n), Some(n2)) = (after.first(), after.get(1))
            && n2.x0 > n.x1
        {
            let x0 = n.x0 - (n2.x0 - n.x1) - w;
            out.push((x0, [(x0 + w, n.x0, mid(&r, n)), (n.x1, n2.x0, mid(n, n2))]));
        }
        out.into_iter().map(|(x0, gaps)| (x0 - r.x0, gaps)).filter(|(d, _)| d.is_finite()).collect()
    }

    /// The correction (snap space, along the row or column) that spaces `r` equally, if one is in
    /// reach.
    fn equal_spacing(&self, r: Rect, threshold: f64, horizontal: bool) -> Option<f64> {
        self.spacings(r, horizontal).into_iter().map(|(d, _)| d).filter(|d| d.abs() <= threshold).min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    /// Labelled lines across the gaps that are equal around `r` in its row or column.
    fn spacing_guides(&self, r: Rect, horizontal: bool) -> Vec<Guide> {
        let mut out: Vec<Guide> = Vec::new();
        for (_, gaps) in self.spacings(r, horizontal).into_iter().filter(|(d, _)| d.abs() < 1e-6) {
            for (from, to, across) in gaps {
                let (p, q) =
                    if horizontal { (Point::new(from, across), Point::new(to, across)) } else { (Point::new(across, from), Point::new(across, to)) };
                let line = Guide { label: Some(crate::distance::label(to - from)), ..Guide::new(p, q) };
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
        out
    }

    /// Page move `d` adjusted so that the moving layers' box keeps its origin on whole pixels of
    /// the snap space (a rotated frame's own, inside one).
    pub fn round_move(&self, d: Vec2) -> Vec2 {
        let Some(b) = self.moving else { return d };
        let l = self.to_space_vec(d);
        self.to_page_vec(Vec2::new((b.x0 + l.x).round() - b.x0, (b.y0 + l.y).round() - b.y0))
    }

    /// [`Self::snap_point`] with the pixel grid: snapping to layers (`threshold`; `None`: off) is
    /// worked out at the point itself, and the page axes it leaves free put the point on the
    /// nearest multiple of `grid` (the grid's cell; `None`: off). In a turned snap space, a snap on
    /// either of its axes moves the point on both page axes, so the grid then leaves it alone.
    pub fn snap_point_on(&self, x: f64, y: f64, threshold: Option<f64>, grid: Option<f64>) -> (f64, f64, Vec<Guide>) {
        let (mut d, mut free) = (Vec2::ZERO, (true, true));
        if let Some(threshold) = threshold {
            let q = self.space.inverse() * Point::new(x, y);
            let (sx, sy, _) = self.snap_spans(&[(q.x, q.y, q.y)], &[(q.y, q.x, q.x)], threshold);
            d = self.to_page_vec(Vec2::new(sx.unwrap_or(0.0), sy.unwrap_or(0.0)));
            free = if self.space == Affine::IDENTITY {
                (sx.is_none(), sy.is_none())
            } else {
                let any = sx.is_some() || sy.is_some();
                (!any, !any)
            };
        }
        if let Some(k) = grid {
            if free.0 {
                d.x = crate::view_state::round_to(x, k) - x;
            }
            if free.1 {
                d.y = crate::view_state::round_to(y, k) - y;
            }
        }
        let guides = if threshold.is_some() {
            let q = self.space.inverse() * Point::new(x + d.x, y + d.y);
            self.to_page(self.guides_spans(&[(q.x, q.y, q.y)], &[(q.y, q.x, q.x)]))
        } else {
            Vec::new()
        };
        (d.x, d.y, guides)
    }

    /// Snap a single page point (resize handles, drawing): the correction (a page vector) and
    /// the guides to draw.
    pub fn snap_point(&self, x: f64, y: f64, threshold: f64) -> (f64, f64, Vec<Guide>) {
        let q = self.space.inverse() * Point::new(x, y);
        let (dx, dy, guides) = self.snap_spans(&[(q.x, q.y, q.y)], &[(q.y, q.x, q.x)], threshold);
        let d = self.to_page_vec(Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0)));
        (d.x, d.y, self.to_page(guides))
    }

    /// Page vector `v` in snap space.
    fn to_space_vec(&self, v: Vec2) -> Vec2 {
        linear(self.space.inverse(), v)
    }

    /// Snap-space vector `v` on the page.
    fn to_page_vec(&self, v: Vec2) -> Vec2 {
        linear(self.space, v)
    }

    /// Guides found in snap space, on the page.
    fn to_page(&self, guides: Vec<Guide>) -> Vec<Guide> {
        if self.space == Affine::IDENTITY {
            return guides;
        }
        guides
            .into_iter()
            .map(|g| {
                let (a, b) = (self.space * Point::new(g.x0, g.y0), self.space * Point::new(g.x1, g.y1));
                Guide { x0: a.x, y0: a.y, x1: b.x, y1: b.y, ..g }
            })
            .collect()
    }

    /// Snap several moving points together (vector points): the correction on each axis (`None`
    /// where nothing was in reach), the guides, and a marker (a zero-length guide) on every target
    /// point a moving point lands on.
    pub fn snap_points(&self, pts: &[Point], threshold: f64) -> (Option<f64>, Option<f64>, Vec<Guide>) {
        let xs: Vec<Span> = pts.iter().map(|p| (p.x, p.y, p.y)).collect();
        let ys: Vec<Span> = pts.iter().map(|p| (p.y, p.x, p.x)).collect();
        let (dx, dy, mut guides) = self.snap_spans(&xs, &ys, threshold);
        let d = Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
        for p in pts.iter().map(|p| *p + d) {
            let marker = Guide::new(p, p);
            if self.points.iter().any(|t| (*t - p).hypot() < 1e-6) && !guides.contains(&marker) {
                guides.push(marker);
            }
        }
        (dx, dy, guides)
    }

    /// Snap moving lines: `xs` are vertical ones (x with the y-span they cover), `ys` horizontal
    /// ones. Returns the nearest correction on each axis within `threshold` and the guides for the
    /// lines that coincide with targets afterwards.
    pub fn snap_spans(&self, xs: &[Span], ys: &[Span], threshold: f64) -> (Option<f64>, Option<f64>, Vec<Guide>) {
        let best = |cands: &[Span], vals: &[Span]| -> Option<f64> {
            let mut best: Option<f64> = None;
            for (line, _, _) in cands {
                for (v, _, _) in vals {
                    let d = line - v;
                    if d.abs() <= threshold && best.is_none_or(|b| d.abs() < b.abs()) {
                        best = Some(d);
                    }
                }
            }
            best
        };
        let (dx, dy) = (best(&self.xs, xs), best(&self.ys, ys));
        let (ox, oy) = (dx.unwrap_or(0.0), dy.unwrap_or(0.0));
        let xs: Vec<Span> = xs.iter().map(|(x, a, b)| (x + ox, a + oy, b + oy)).collect();
        let ys: Vec<Span> = ys.iter().map(|(y, a, b)| (y + oy, a + ox, b + ox)).collect();
        (dx, dy, self.guides_spans(&xs, &ys))
    }

    /// The correction along one axis (x when `vertical`, else y) to the nearest target line within
    /// `threshold`, in snap space. A guide moves on its own axis only, so the other is left alone.
    pub fn snap_axis(&self, vertical: bool, offset: f64, threshold: f64) -> Option<f64> {
        if !offset.is_finite() || !threshold.is_finite() || threshold < 0.0 {
            return None;
        }
        let lines = if vertical { &self.xs } else { &self.ys };
        lines.iter().map(|(v, _, _)| v - offset).filter(|d| d.is_finite() && d.abs() <= threshold).min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    /// Guide lines for edges of `r` that coincide with targets.
    pub fn guides_for(&self, r: Rect) -> Vec<Guide> {
        let (xs, ys) = rect_spans(r);
        self.guides_spans(&xs, &ys)
    }

    /// Guides for moving lines (as in [`Self::snap_spans`]) that coincide with targets, each
    /// spanning the line and the targets on it.
    fn guides_spans(&self, xs: &[Span], ys: &[Span]) -> Vec<Guide> {
        let span = |cands: &[Span], (v, a, b): Span| -> Option<(f64, f64)> {
            let hits: Vec<&Span> = cands.iter().filter(|(l, _, _)| (l - v).abs() < 1e-6).collect();
            (!hits.is_empty()).then(|| (hits.iter().map(|h| h.1).fold(a, f64::min).max(-1e6), hits.iter().map(|h| h.2).fold(b, f64::max).min(1e6)))
        };
        let mut out = Vec::new();
        for x in xs {
            if let Some((y0, y1)) = span(&self.xs, *x) {
                out.push(Guide::new(Point::new(x.0, y0), Point::new(x.0, y1)));
            }
        }
        for y in ys {
            if let Some((x0, x1)) = span(&self.ys, *y) {
                out.push(Guide::new(Point::new(x0, y.0), Point::new(x1, y.0)));
            }
        }
        out
    }
}

/// Snap a guide on `owner` (a page or a top-level frame) to the nearest layer edge or centre along
/// its own axis, within `UNMEASURED_SNAP_PX` screen pixels at `zoom`. Returns the new offset in `owner`'s
/// coordinates, or `None` when nothing is in reach.
pub fn snap_guide(doc: &Document, page: NodeId, owner: NodeId, vertical: bool, offset: f64, zoom: f64) -> Option<f64> {
    // The guide moves along the owner's own axis (x for a vertical guide, y for a horizontal one),
    // which the owner's transform may scale: convert the screen-pixel reach into owner units.
    let [a, b, c, d, _, _] = doc.world_transform(owner).as_coeffs();
    let axis = if vertical { a.hypot(b) } else { c.hypot(d) };
    let threshold = UNMEASURED_SNAP_PX / (zoom.max(1e-6) * axis.max(1e-6));
    Targets::gather_for_guide(doc, page, owner).snap_axis(vertical, offset, threshold).map(|d| offset + d).filter(|v| v.is_finite())
}

/// Where a guide dragged to offset `v` lands: on `snapped` (a layer edge or centre from
/// [`snap_guide`]) when there is one, else on the nearest multiple of the pixel grid's cell `grid`
/// (`None`: Snap to pixel grid off, so to hundredths).
pub fn place_guide_offset(v: f64, snapped: Option<f64>, grid: Option<f64>) -> f64 {
    match (snapped, grid) {
        (Some(s), _) => s,
        (None, Some(step)) => crate::view_state::round_to(v, step),
        (None, None) => (v * 100.0).round() / 100.0,
    }
}

impl crate::Session {
    /// `t` limited to the canvas the viewport shows (see [`Targets::in_view`]), checked on every
    /// pointer move so layers panned into view while dragging become targets.
    pub(crate) fn visible_targets(&self, t: &Targets) -> Targets {
        self.ds().map(|ds| t.in_view(ds.view.page_rect())).unwrap_or_else(|_| t.clone())
    }
}

/// Whether parallelogram `q` (corners in order) and `r` share any point: neither the box's axes
/// nor `q`'s two edge directions separate them.
fn quad_meets(q: &[Point; 4], r: Rect) -> bool {
    let corners = corners(r);
    let apart = |n: Vec2| {
        let span = |ps: &[Point]| ps.iter().map(|p| n.dot(p.to_vec2())).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(v), b.max(v)));
        let ((a0, a1), (b0, b1)) = (span(q), span(&corners));
        a1 < b0 || b1 < a0
    };
    ![Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0), q[1] - q[0], q[3] - q[0]].into_iter().map(|e| Vec2::new(-e.y, e.x)).any(apart)
}

/// `r`'s edge and centre lines: x lines across its y-span, y lines across its x-span.
fn box_lines(r: Rect) -> ([Span; 3], [Span; 3]) {
    ([r.x0, r.center().x, r.x1].map(|x| (x, r.y0, r.y1)), [r.y0, r.center().y, r.y1].map(|y| (y, r.x0, r.x1)))
}

/// `r`'s corners, clockwise from its origin.
fn corners(r: Rect) -> [Point; 4] {
    [r.origin(), Point::new(r.x1, r.y0), Point::new(r.x1, r.y1), Point::new(r.x0, r.y1)]
}

/// The parent of the moving layers (the first one's), or the page.
fn parent_of(doc: &Document, page: NodeId, moving: &[NodeId]) -> NodeId {
    moving.first().and_then(|m| doc.node(*m)).and_then(|n| n.parent).unwrap_or(page)
}

/// Vector `v` mapped by `m` (without its translation).
fn linear(m: Affine, v: Vec2) -> Vec2 {
    let [a, b, c, d, _, _] = m.as_coeffs();
    Vec2::new(a * v.x + c * v.y, b * v.x + d * v.y)
}

/// A box's edges and centre lines as moving lines (see [`Targets::snap_spans`]).
fn rect_spans(r: Rect) -> ([Span; 3], [Span; 3]) {
    let c = r.center();
    ([(r.x0, r.y0, r.y1), (c.x, r.y0, r.y1), (r.x1, r.y0, r.y1)], [(r.y0, r.x0, r.x1), (c.y, r.x0, r.x1), (r.y1, r.x0, r.x1)])
}
