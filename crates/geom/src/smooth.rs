//! Smooth curves from freehand pointer samples.

use kurbo::{BezPath, Point, Vec2};

/// A smooth curve through `points`, drawn by hand, with the jitter taken out: the hand's tremor
/// and the pointer's rounding to whole pixels, which a path through the raw samples follows as a
/// jagged run of short segments and kinks (#3224).
///
/// - Samples closer than `spacing` to the last one kept are dropped, so a slow stroke's samples
///   one pixel apart no longer step back and forth along the pixel grid.
/// - Each sample left is moved to the Gaussian-weighted mean of its neighbours, weighed by how far
///   along the stroke they are (`sigma`), over a window as long on both sides, so the window
///   shrinks towards a fixed point, and a stroke drawn fast, its samples far apart, hardly moves.
/// - Of the smoothed samples, only those needed to keep within `accuracy` of them are kept
///   (Ramer–Douglas–Peucker), and a cubic runs from each to the next, passing each point along the
///   line between the points either side of it, so the stroke turns without a kink anywhere. Its
///   handles are kept short enough that no cubic strays more than `accuracy` from the line between
///   its ends, so the curve keeps within twice `accuracy` of the smoothed samples.
/// - The two ends stay where they were drawn, and so does a sample where the stroke turns back by
///   more than a right angle: a scribble's turns stay sharp corners. A stroke that never gets
///   `spacing` from where it started keeps its farthest sample, so it is never lost.
///
/// Samples that aren't finite are skipped. The lengths are in the samples' units; `spacing` or
/// `sigma` not positive leaves that step out. Fewer than two distinct samples make an empty path.
/// Thinning, smoothing and the curves take time linear in the number of samples; the reduction
/// takes `n log n` on a typical stroke.
pub fn smooth_stroke(points: &[Point], spacing: f64, sigma: f64, accuracy: f64) -> BezPath {
    let pts = thin(points, spacing);
    let corners = turns_back(&pts);
    let pts = smoothed(&pts, &corners, sigma);
    let keep = reduced(&pts, &corners, accuracy);
    let (pts, corners): (Vec<Point>, Vec<bool>) = keep.iter().filter_map(|&i| Some((*pts.get(i)?, corners.get(i).copied().unwrap_or(true)))).unzip();
    curve_through(&pts, &corners, accuracy)
}

/// The finite samples of `points` at least `spacing` apart (and never two the same), keeping the
/// first and the last. A stroke that stays within `spacing` of where it started keeps the sample
/// farthest from there too, so a short out-and-back stroke doesn't shrink to a point.
fn thin(points: &[Point], spacing: f64) -> Vec<Point> {
    let mut finite = points.iter().copied().filter(|p| p.is_finite());
    let Some(first) = finite.next() else { return Vec::new() };
    let mut out = vec![first];
    let mut last = first;
    let mut far = first;
    for p in finite {
        last = p;
        if (p - first).hypot2() > (far - first).hypot2() {
            far = p;
        }
        if out.last().is_none_or(|q| p != *q && (p - *q).hypot() >= spacing) {
            out.push(p);
        }
    }
    if out.len() == 1 {
        if far != first {
            out.push(far);
        }
        if last != far {
            out.push(last);
        }
        return out;
    }
    // The stroke ends where it was let go, in place of a kept sample too close to it, unless the
    // stroke turns back there: then the turn stays, and the end is added after it, so a stroke out
    // and back to near where it started doesn't become a short line.
    if out.last() != Some(&last) {
        let n = out.len();
        let turns_back = match (n.checked_sub(2).and_then(|k| out.get(k)), out.last()) {
            (Some(prev), Some(kept)) => (*kept - *prev).dot(last - *kept) < 0.0,
            _ => true,
        };
        if !turns_back {
            out.pop();
        }
        out.push(last);
    }
    out
}

/// Which of `pts` stay where they are: the ends, and each point where the stroke turns back by
/// more than a right angle.
fn turns_back(pts: &[Point]) -> Vec<bool> {
    (0..pts.len())
        .map(|i| match (i.checked_sub(1).and_then(|k| pts.get(k)), pts.get(i), pts.get(i + 1)) {
            (Some(a), Some(b), Some(c)) => (*b - *a).dot(*c - *b) < 0.0,
            _ => true,
        })
        .collect()
}

/// `pts` with each point that isn't a corner moved to the Gaussian-weighted mean of the points
/// as far along the stroke on either side of it, up to three `sigma` and never past a corner.
fn smoothed(pts: &[Point], corners: &[bool], sigma: f64) -> Vec<Point> {
    if !(sigma > 0.0 && sigma.is_finite()) {
        return pts.to_vec();
    }
    let n = pts.len();
    let is_corner = |i: usize| corners.get(i).copied().unwrap_or(true);
    // How far along the stroke each point is.
    let mut along = Vec::with_capacity(n);
    let mut total = 0.0;
    for (i, p) in pts.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).and_then(|k| pts.get(k)) {
            total += (*p - *prev).hypot();
        }
        along.push(total);
    }
    let at = |k: usize| along.get(k).copied().unwrap_or(0.0);
    // The next corner from each point on.
    let mut next = vec![n.saturating_sub(1); n];
    let mut corner = n.saturating_sub(1);
    for (i, k) in next.iter_mut().enumerate().rev() {
        if is_corner(i) {
            corner = i;
        }
        *k = corner;
    }
    let mut out = pts.to_vec();
    let mut lo = 0;
    for (i, o) in out.iter_mut().enumerate() {
        if is_corner(i) {
            lo = i;
            continue;
        }
        let hi = next.get(i).copied().unwrap_or(i);
        let s = at(i);
        let reach = (3.0 * sigma).min(s - at(lo)).min(at(hi) - s);
        // Only the points within reach, found by how far along they are: the work stays linear in
        // the stroke's length however long it runs between corners.
        let span = along.get(lo..=hi).unwrap_or_default();
        let (first, last) = (lo + span.partition_point(|&a| a < s - reach), lo + span.partition_point(|&a| a <= s + reach));
        let (mut sum, mut weight) = (Vec2::ZERO, 0.0);
        for j in first..last {
            if let Some(p) = pts.get(j) {
                let w = (-0.5 * ((at(j) - s) / sigma).powi(2)).exp();
                sum += p.to_vec2() * w;
                weight += w;
            }
        }
        if weight > 0.0 {
            *o = (sum / weight).to_point();
        }
    }
    out
}

/// The indices of the points of `pts` to keep so the polyline through them stays within
/// `accuracy` of the one through all of them: Ramer–Douglas–Peucker between each corner and the
/// next, the corners all kept.
fn reduced(pts: &[Point], corners: &[bool], accuracy: f64) -> Vec<usize> {
    let mut keep = vec![false; pts.len()];
    let fixed: Vec<usize> = (0..pts.len()).filter(|&i| corners.get(i).copied().unwrap_or(true)).collect();
    for &i in &fixed {
        if let Some(k) = keep.get_mut(i) {
            *k = true;
        }
    }
    let mut todo: Vec<(usize, usize)> = fixed.windows(2).filter_map(|w| Some((*w.first()?, *w.get(1)?))).collect();
    while let Some((a, b)) = todo.pop() {
        let (Some(&pa), Some(&pb)) = (pts.get(a), pts.get(b)) else { continue };
        let line = kurbo::Line::new(pa, pb);
        let far = (a + 1..b)
            .filter_map(|i| Some((i, kurbo::ParamCurveNearest::nearest(&line, *pts.get(i)?, 1e-9).distance_sq)))
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, d2)) = far
            && d2 > accuracy * accuracy
        {
            if let Some(k) = keep.get_mut(i) {
                *k = true;
            }
            todo.extend([(a, i), (i, b)]);
        }
    }
    (0..pts.len()).filter(|&i| keep.get(i).copied().unwrap_or(false)).collect()
}

/// How far a cubic strays from its chord at most, as a share of the farthest its handles reach off
/// the chord: `3t(1-t)` at its peak, `t = 1/2`.
const BOW: f64 = 0.75;

/// A cubic from each of `pts` to the next. Each point that isn't a corner is passed along the line
/// halfway between the directions from the point before it and to the point after it, with
/// handles on both sides a third of the shorter of its two segments long, so the curve neither
/// kinks there nor bulges off a long segment beside a short one. Each handle is shortened further
/// until it reaches no more than `accuracy / BOW` off its segment, so no cubic strays more than
/// `accuracy` from the line between its ends: a sharp bend between sparse points stays a bend
/// rounded within `accuracy` instead of bowing out (#1741). At a corner, and at the ends, each
/// handle aims a third of the way along its own segment.
fn curve_through(pts: &[Point], corners: &[bool], accuracy: f64) -> BezPath {
    let mut path = BezPath::new();
    let Some(first) = pts.first() else { return path };
    if pts.len() < 2 {
        return path;
    }
    path.move_to(*first);
    // The direction the curve passes point `i` and its handles' length, or None at a corner.
    let through = |i: usize| -> Option<(Vec2, f64)> {
        if corners.get(i).copied().unwrap_or(true) {
            return None;
        }
        let (a, b, c) = (*pts.get(i.checked_sub(1)?)?, *pts.get(i)?, *pts.get(i + 1)?);
        let d = (b - a).normalize() + (c - b).normalize();
        (d.hypot2() > 1e-12).then(|| (d.normalize(), (b - a).hypot().min((c - b).hypot()) / 3.0))
    };
    // How long a handle along `d` may be on a segment along `chord`.
    let capped = |d: Vec2, len: f64, chord: Vec2| -> f64 {
        let off = d.cross(chord.normalize()).abs();
        if accuracy.is_finite() && accuracy >= 0.0 && off > 0.0 { len.min(accuracy / BOW / off) } else { len }
    };
    for (i, w) in pts.windows(2).enumerate() {
        let (Some(&a), Some(&b)) = (w.first(), w.get(1)) else { continue };
        let out = through(i).map_or(a + (b - a) / 3.0, |(d, len)| a + d * capped(d, len, b - a));
        let into = through(i + 1).map_or(b - (b - a) / 3.0, |(d, len)| b - d * capped(d, len, b - a));
        path.curve_to(out, into, b);
    }
    path
}
