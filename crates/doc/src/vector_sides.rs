//! Bounded winding probes shared by aligned stroke outlines and hit testing.
use crate::{StrokeProps, VectorNetwork, WindingRule};
use figcraft_geom::kurbo::{BezPath, CubicBez, ParamCurve as _, ParamCurveDeriv as _, Point, Shape as _, Vec2};

impl VectorNetwork {
    /// Repeated fill elements across all aligned stroke colours of one network.
    /// As for a fold of boolean operations, count the whole fill at each step.
    pub const MAX_STROKE_CLIP_ELEMENTS: usize = 4_000_000;

    /// Which edges have fill on just one side, on a network with corners already
    /// drawn in. A non-zero loop inside another can be filled on both sides.
    /// If clipping all colours would exceed the budget, both rendering and hit
    /// testing keep every edge centred at its own weight.
    pub fn stroke_boundaries(&self, fill: &BezPath, props: &StrokeProps, layer_painted: bool, clip_budget: usize) -> Vec<bool> {
        let uses = self.loop_uses();
        let by_loops =
            self.regions.iter().any(|r| r.winding == WindingRule::EvenOdd) || self.regions.iter().map(|r| r.loops.len()).sum::<usize>() <= 1;
        let rows = if by_loops { None } else { FillRows::new(fill, uses.len().saturating_mul(2 * PROBES)) };
        let mut edges: Vec<bool> = uses
            .into_iter()
            .enumerate()
            .map(|(i, used)| {
                if used == 0 {
                    return false;
                }
                if let Some(rows) = &rows
                    && let Some(c) = self.cubic(i)
                    && let Some([(_, a), (_, b)]) = rows.probe(c, used)
                {
                    return (a == 0) != (b == 0);
                }
                used % 2 == 1
            })
            .collect();
        let size = fill.elements().len();
        if size.saturating_mul(edges.len()) > clip_budget {
            let mut styles = std::collections::HashSet::new();
            for (s, &boundary) in self.segments.iter().zip(&edges) {
                let style = s.stroke.unwrap_or_default();
                let w = style.weight.unwrap_or(props.weight);
                if boundary && style.color.map_or(layer_painted, |c| c.a > 0.0) && w.is_finite() && w > 0.0 {
                    styles.insert(style.to_bits());
                    if size.saturating_mul(styles.len()) > clip_budget {
                        edges.fill(false);
                        break;
                    }
                }
            }
        }
        edges
    }
}

/// How far beside a segment's middle the fill is asked at first, as a share of the larger of the
/// middle's coordinates and the segment's length: well above what a winding number is worked out
/// to (about 1e-16 of the coordinates).
const PROBE: f64 = 1e-7;

/// How often that step is shortened to a quarter, at most, before the loops decide.
const PROBES: usize = 12;

/// Segments looked at, at most, to place a network's segments by the fill beside them.
const MAX_LOOKS: usize = 50_000_000;

/// A fill's segments by the rows they cross, for the winding number at many points: a point
/// looks at the segments of its row only. (Asking the path itself goes through all of it for
/// every point: a network of many shapes times its own size.)
pub struct FillRows {
    top: f64,
    height: f64,
    rows: Vec<BezPath>,
}

impl FillRows {
    /// Probe the fill on both sides of the middle of a segment. Return the points
    /// too, so the caller can check the individual region under an overlapping fill.
    pub fn probe(&self, c: CubicBez, used: usize) -> Option<[(Point, i32); 2]> {
        let (at, mut along) = (c.eval(0.5), c.deriv().eval(0.5).to_vec2());
        if along.hypot2() == 0.0 {
            along = c.p3 - c.p0;
        }
        let across = Vec2::new(-along.y, along.x).normalize();
        // How far off: a small share of the numbers the point is written in to begin
        // with, and less until the two sides differ as the loops say they must (by one
        // winding for each time the segment is in a loop, so odd or even with them).
        // A step that reaches past a thin shape's other edge doesn't, and is shortened.
        let length = (c.p1 - c.p0).hypot() + (c.p2 - c.p1).hypot() + (c.p3 - c.p2).hypot();
        let mut off = at.x.abs().max(at.y.abs()).max(length) * PROBE;
        for _ in 0..PROBES {
            let side = across * off;
            if !side.is_finite() || at + side == at {
                break;
            }
            let (one, other) = (self.winding(at + side), self.winding(at - side));
            if (one - other).rem_euclid(2) as usize == used % 2 {
                return Some([(at + side, one), (at - side, other)]);
            }
            off /= 4.0;
        }
        None
    }

    /// The rows for `asks` points, or `None` when they would look at more than [`MAX_LOOKS`]
    /// segments between them. The rows hold eight times the fill's segments at most: there are
    /// fewer rows where segments are tall and would be in many of them.
    pub fn new(fill: &BezPath, asks: usize) -> Option<Self> {
        let bounds = fill.bounding_box();
        let spans: Vec<(f64, f64)> = fill.segments().map(|s| s.bounding_box()).map(|b| (b.y0, b.y1)).collect();
        let mut count = (spans.len() as f64).sqrt().ceil().clamp(1.0, 4096.0) as usize;
        let height = loop {
            let height = bounds.height() / count as f64;
            let held: usize = spans.iter().map(|(a, z)| row(bounds.y0, height, count, *z) - row(bounds.y0, height, count, *a) + 1).sum();
            if held <= spans.len().saturating_mul(8) || count == 1 {
                break height;
            }
            count /= 2;
        };
        // All the queries may land in one dense row even if the others are empty.
        // The loop below already visits at most eight entries per segment on average.
        let mut looks = vec![0usize; count];
        let mut rows = vec![BezPath::new(); count];
        for seg in fill.segments() {
            let b = seg.bounding_box();
            for r in row(bounds.y0, height, count, b.y0)..=row(bounds.y0, height, count, b.y1) {
                let cost = looks.get_mut(r)?;
                *cost = cost.saturating_add(asks);
                if *cost > MAX_LOOKS {
                    return None;
                }
                if let Some(r) = rows.get_mut(r) {
                    r.move_to(seg.start());
                    r.push(seg.as_path_el());
                }
            }
        }
        Some(Self { top: bounds.y0, height, rows })
    }

    /// The winding number of the fill at `p`: the sum over the segments level with it.
    pub fn winding(&self, p: Point) -> i32 {
        self.rows.get(row(self.top, self.height, self.rows.len(), p.y)).map_or(0, |r| r.winding(p))
    }
}

/// The row `y` is in, of `count` rows of `height` from `top` down.
fn row(top: f64, height: f64, count: usize, y: f64) -> usize {
    if !(height > 0.0 && y.is_finite()) {
        return 0;
    }
    (((y - top) / height).floor().max(0.0) as usize).min(count.saturating_sub(1))
}

#[test]
fn segment_stroke_winding_budget_covers_the_busiest_row() {
    let mut fill = BezPath::new();
    for y in [0.0, 1.0, 2.0, 3.0, 1_000_000.0] {
        fill.move_to((0.0, y));
        fill.line_to((1.0, y + 1.0));
    }
    // A distant edge lowers the average, but all probes can be in the first row.
    assert!(FillRows::new(&fill, MAX_LOOKS / 3).is_none());
    assert!(FillRows::new(&fill, MAX_LOOKS / 4).is_some());
}
