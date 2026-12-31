//! Keep the brush along the original stroke path. Changes of ink partition a
//! stretch shape or choose which paint owns a scatter copy. They do not start
//! another brush, pressure profile or allowance for copies.

use super::{BrushKind, EDGE, LineMarks, MAX_COPIES, Marks, brush_shape, end_cap, section, stamp, stretch, stretch_bands, stretch_joins};
use figcraft_doc::{Brush, StrokeCap, StrokeProps, StrokeRun, VectorNetwork};
use figcraft_geom::kurbo::{BezPath, Point, Shape as _, Vec2};
use figcraft_geom::measure::{Polyline, SubpathEnds, polylines_with_ends};

struct Span {
    start: f64,
    end: f64,
    last: usize,
    ink: usize,
    width: f64,
    marks: LineMarks,
}

// Each path element ends at the recorded sample of the original polyline.
// Group consecutive edges, including curves traversed opposite their storage.
fn spans(line: &Polyline, ends: &SubpathEnds, run: &StrokeRun, owners: &[usize], widths: &[f64]) -> Option<Vec<Span>> {
    let mut spans = Vec::<Span>::new();
    let mut start = 0.0;
    for (&edge, &last) in run.segments.iter().zip(&ends.ends) {
        let ink = *owners.get(edge)?;
        let end = *line.lengths.get(last)? / line.length();
        if end <= start {
            continue;
        }
        if let Some(tail) = spans.last_mut().filter(|s| s.ink == ink) {
            tail.end = end;
            tail.last = last;
        } else {
            spans.push(Span { start, end, last, ink, width: *widths.get(ink)?, marks: LineMarks::default() });
        }
        start = end;
    }
    Some(spans)
}

/// Clip each band to the ink intervals in brush space, before bending it.
/// The two sides of each preset run monotonically along x. Closing a piece
/// connects those sides at the cut, with no cap or taper there.
fn split_band(band: &[Point], parts: &[Span]) -> Vec<Vec<Point>> {
    let mut clipped = vec![Vec::new(); parts.len()];
    for pair in band.windows(2) {
        let &[a, b] = pair else { continue };
        let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
        let first = parts.partition_point(|s| s.end <= lo);
        for (span, piece) in parts.iter().zip(&mut clipped).skip(first) {
            if span.start >= hi {
                break;
            }
            if span.width == 0.0 {
                continue;
            }
            for p in [a, b] {
                let x = p.x.clamp(span.start, span.end);
                let q = if p.x == x { p } else { Point::new(x, a.lerp(b, (x - a.x) / (b.x - a.x)).y) };
                if piece.last() != Some(&q) {
                    piece.push(q);
                }
            }
        }
    }
    clipped
}

/// At a cut the normal must belong to the painted side. Sampling the
/// outgoing leg at the end of a band bends that band into a hidden turn.
fn at_ink(line: &Polyline, parts: &[Span], i: usize, t: f64) -> Option<(Point, Vec2)> {
    let part = parts.get(i)?;
    if t == part.end && parts.get(i + 1).is_some_and(|s| s.width == 0.0) {
        let p = *line.points.get(part.last)?;
        let a = *line.points.get(part.last.checked_sub(1)?)?;
        return Some((p, (p - a).turn_90().normalize()));
    }
    if t == part.start
        && let Some(prev) = i.checked_sub(1).and_then(|j| parts.get(j)).filter(|s| s.width == 0.0)
    {
        let p = *line.points.get(prev.last)?;
        let b = *line.points.get(prev.last + 1)?;
        return Some((p, (b - p).turn_90().normalize()));
    }
    line.at(t)
}

struct Trail<'a> {
    line: &'a Polyline,
    parts: Vec<Span>,
}

/// Lay out one stream of copies. Distances are measured in units of the
/// local spacing, so changing the weight keeps the fractional step and seed.
fn scatter(out: &mut [BezPath], unit: &BezPath, mut trails: Vec<Trail<'_>>, brush: &Brush, weight: f64, pressure: &dyn Fn(f64) -> f64) {
    let b = brush.sanitized();
    let slots = |line: &Polyline, s: &Span| {
        let width = if s.width > 0.0 { s.width } else { weight };
        (s.end - s.start) * line.length() / (b.spacing * width).max(1e-3)
    };
    let total: f64 = trails.iter().map(|t| t.parts.iter().map(|s| slots(t.line, s)).sum::<f64>()).sum();
    let step = (total / MAX_COPIES as f64).max(1.0);
    if b.reversed {
        trails.reverse();
    }
    let mut i = 0;
    for Trail { line, mut parts } in trails {
        if b.reversed {
            parts.reverse();
        }
        let mut next = step * 0.5;
        for s in parts {
            let count = slots(line, &s);
            while next < count {
                if i == MAX_COPIES {
                    return;
                }
                let offset = (s.end - s.start) * next / count;
                let (t, sign) = if b.reversed { (s.end - offset, -1.0) } else { (s.start + offset, 1.0) };
                if s.width > 0.0
                    && let Some((p, n)) = line.at(t)
                    && let Some(area) = out.get_mut(s.ink)
                {
                    let xf = stamp(&b, i as u64, p, n * sign, s.width, s.width * pressure(t));
                    area.extend(unit.iter().map(|el| xf * el));
                }
                i += 1;
                next += step;
            }
            next -= count;
        }
    }
}

/// A point joins two painted edges. A hidden neighbour leaves an open end,
/// including at the seam shared by the first and last edges of a loop.
fn distribute_joins(parts: &mut [Span], line: &Polyline, lm: LineMarks) -> Option<()> {
    if parts.last().is_some_and(|s| s.width > 0.0)
        && let Some(first) = parts.first_mut().filter(|s| s.width > 0.0)
    {
        first.marks.seam = lm.seam;
    }
    for (i, join) in lm.joins {
        let x = line.lengths.get(i)? / line.length();
        let at = parts.partition_point(|s| s.end < x);
        let left = parts.get(at)?;
        if left.width > 0.0 && (x < left.end || parts.get(at + 1).is_some_and(|s| s.width > 0.0)) {
            parts.get_mut(at)?.marks.joins.push((i, join));
        }
    }
    Some(())
}

pub(crate) fn edge_outlines(net: &VectorNetwork, props: &StrokeProps, owners: &[usize], widths: &[f64]) -> Option<Vec<BezPath>> {
    let brush = props.brush.as_ref()?;
    let (kind, unit) = brush_shape(brush)?;
    let runs = net.stroke_path_runs();
    let mut path = BezPath::new();
    for run in &runs {
        path.extend(run.path.iter());
    }
    let (lines, _) = polylines_with_ends(&path)?;
    let marks = Marks::new(net);
    let profile = props.profile().map(|pr| pr.sanitized());
    let pressure = |t| profile.as_ref().map_or(1.0, |p| p.scale_at(t));
    let bands = (kind == BrushKind::Stretch).then(|| stretch_bands(&unit, lines.len()));
    let mut out = vec![BezPath::new(); widths.len()];
    let mut heads = vec![BezPath::new(); widths.len()];
    let mut trails = Vec::new();
    for (line, ends) in &lines {
        let run = runs.get(ends.subpath)?;
        let mut parts = spans(line, ends, run, owners, widths)?;
        let lm = marks.as_ref().map(|m| m.line(line, ends, run)).unwrap_or_default();
        if !line.closed {
            for (end, part, layer, outer) in
                [(false, parts.first(), props.cap_start, ends.subpath == 0), (true, parts.last(), props.cap_end, ends.subpath + 1 == runs.len())]
            {
                let Some(part) = part.filter(|s| s.width > 0.0) else { continue };
                let target = out.get_mut(part.ink)?;
                let cap = if end { lm.caps[1] } else { lm.caps[0] };
                let across =
                    if bands.is_some() { section(&unit, if end { 1.0 - EDGE } else { EDGE }) } else { vec![(-0.5, 0.5, unit.winding(Point::ZERO))] };
                end_cap(target, line, cap, end, &across, bands.is_none(), &|t| part.width * pressure(t));
                let arrow = cap.unwrap_or(if outer { layer } else { StrokeCap::None });
                if arrow.is_arrow()
                    && let Some(head) = crate::arrowhead(&run.path, arrow, part.width, end)
                {
                    heads.get_mut(part.ink)?.extend(head);
                }
            }
        }
        let Some(bands) = &bands else {
            trails.push(Trail { line, parts });
            continue;
        };
        distribute_joins(&mut parts, line, lm)?;
        for band in bands {
            for (i, (s, piece)) in parts.iter().zip(split_band(band, &parts)).enumerate() {
                stretch(out.get_mut(s.ink)?, &piece, |t| at_ink(line, &parts, i, t), &|t| s.width * pressure(t));
            }
        }
        for s in parts.iter().filter(|s| s.width > 0.0 && (s.marks.seam.is_some() || !s.marks.joins.is_empty())) {
            stretch_joins(out.get_mut(s.ink)?, &unit, line, &s.marks, props.miter_limit.clamp(1.0, 100.0), &|t| s.width * pressure(t));
        }
    }
    if kind == BrushKind::Scatter {
        scatter(&mut out, &unit, trails, brush, props.weight, &pressure);
    }
    // A ribbon and an arrow may wind in opposite directions.
    Some(out.into_iter().zip(heads).map(|(area, arrows)| crate::with_heads(area, arrows, false)).collect())
}
