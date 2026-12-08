//! Raster tracing (Vectorize): an image's pixels as filled paths, one per colour.
//!
//! The opaque pixels are reduced to at most `colors` colours (k-means from spread-out seeds).
//! The colours are stacked largest first, and each one's shape takes in every colour above it, so
//! the layers overlap instead of meeting edge to edge (no hairline gaps between them) and a speck
//! dropped from one shows the layer under it. Each shape's pixel outline is simplified, and its
//! gentle bends become curves while its corners stay sharp.

use figcraft_geom::{BezPath, Point};

/// A pixel at least this opaque is traced; a fainter one is left out.
const OPAQUE: u8 = 128;
/// The colours are fitted to at most this many sampled pixels.
const SAMPLES: usize = 20_000;
/// A colour of fewer of the pixels than this share is left out (see [`kmeans`]).
const MIN_SHARE: f64 = 0.005;
/// A bend sharper than this (the cosine of the turn) stays a corner; gentler ones become curves.
const CORNER_COS: f64 = 0.6;

#[derive(Clone, Copy, Debug)]
pub struct TraceOptions {
    /// At most this many colours (at least 1).
    pub colors: usize,
    /// Areas of fewer pixels than this are dropped (the layer under them shows).
    pub speckle: usize,
    /// How far, in pixels, a simplified outline may stray from the pixels' edges.
    pub tolerance: f64,
}

/// One colour's shape: a path in pixel units (y down), filled by the non-zero rule.
#[derive(Clone, Debug)]
pub struct Traced {
    pub rgb: [u8; 3],
    /// The colour's mean opacity, 0..1.
    pub opacity: f64,
    pub path: BezPath,
}

/// Trace `w` × `h` premultiplied RGBA pixels into shapes, bottom first. Transparent areas get
/// none.
pub fn trace(rgba: &[u8], w: usize, h: usize, o: &TraceOptions) -> Vec<Traced> {
    let n = w.saturating_mul(h);
    if n == 0 || rgba.len() < n * 4 {
        return Vec::new();
    }
    let color = |i: usize| {
        let p = &rgba[i * 4..i * 4 + 4];
        let a = f32::from(p[3].max(1));
        [0, 1, 2].map(|c| (f32::from(p[c]) * 255.0 / a).min(255.0))
    };
    let opaque: Vec<usize> = (0..n).filter(|&i| rgba[i * 4 + 3] >= OPAQUE).collect();
    if opaque.is_empty() {
        return Vec::new();
    }
    let step = opaque.len().div_ceil(SAMPLES);
    let samples: Vec<[f32; 3]> = opaque.iter().step_by(step).map(|&i| color(i)).collect();
    let centres = kmeans(&samples, o.colors.clamp(1, 255));
    // Each opaque pixel's colour; transparent ones none.
    let mut label = vec![u8::MAX; n];
    let mut area = vec![0usize; centres.len()];
    let mut alpha = vec![0u64; centres.len()];
    for &i in &opaque {
        let k = nearest(&centres, &color(i));
        label[i] = k as u8;
        area[k] += 1;
        alpha[k] += u64::from(rgba[i * 4 + 3]);
    }
    let mut order: Vec<usize> = (0..centres.len()).filter(|&k| area[k] > 0).collect();
    order.sort_by(|a, b| area[*b].cmp(&area[*a]));
    let mut rank = vec![usize::MAX; centres.len()];
    for (r, &k) in order.iter().enumerate() {
        rank[k] = r;
    }
    order
        .iter()
        .enumerate()
        .filter_map(|(r, &k)| {
            let mut mask: Vec<bool> = label.iter().map(|&l| l != u8::MAX && rank[usize::from(l)] >= r).collect();
            drop_specks(&mut mask, w, h, o.speckle);
            let path = outline_path(&mask, w, h, o.tolerance);
            let c = centres[k];
            let opacity = alpha[k] as f64 / area[k] as f64 / 255.0;
            (!path.elements().is_empty()).then(|| Traced {
                rgb: c.map(|v| v.round().clamp(0.0, 255.0) as u8),
                opacity: if opacity > 0.98 { 1.0 } else { opacity },
                path,
            })
        })
        .collect()
}

fn dist2(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    (0..3).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum()
}

fn nearest(centres: &[[f32; 3]], c: &[f32; 3]) -> usize {
    (0..centres.len()).min_by(|a, b| dist2(&centres[*a], c).total_cmp(&dist2(&centres[*b], c))).unwrap_or(0)
}

/// At most `k` colours for `samples`: seeds as far apart as they go, then a few k-means rounds.
/// Colours of fewer than [`MIN_SHARE`] of the samples (the blend along an edge between two
/// colours, mostly) are left out; their pixels go to the nearest colour kept.
fn kmeans(samples: &[[f32; 3]], k: usize) -> Vec<[f32; 3]> {
    let Some(first) = samples.first() else { return Vec::new() };
    let mut centres = vec![*first];
    let mut near: Vec<f32> = samples.iter().map(|s| dist2(s, first)).collect();
    while centres.len() < k {
        let Some((i, d)) = near.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else { break };
        // Fewer distinct colours than asked for.
        if *d < 1.0 {
            break;
        }
        let seed = samples[i];
        centres.push(seed);
        for (m, s) in near.iter_mut().zip(samples) {
            *m = m.min(dist2(s, &seed));
        }
    }
    let mut counts = Vec::new();
    for _ in 0..8 {
        let mut sums = vec![([0.0f64; 3], 0usize); centres.len()];
        for s in samples {
            let (sum, count) = &mut sums[nearest(&centres, s)];
            (0..3).for_each(|c| sum[c] += f64::from(s[c]));
            *count += 1;
        }
        counts = sums.iter().map(|(_, n)| *n).collect();
        for (c, (sum, count)) in centres.iter_mut().zip(sums) {
            if count > 0 {
                *c = sum.map(|v| (v / count as f64) as f32);
            }
        }
    }
    let most = counts.iter().copied().max().unwrap_or(0);
    let least = (samples.len() as f64 * MIN_SHARE) as usize;
    centres.into_iter().zip(counts).filter(|(_, n)| *n >= least || *n == most).map(|(c, _)| c).collect()
}

/// Clear the 4-connected areas of `mask` smaller than `min` pixels.
fn drop_specks(mask: &mut [bool], w: usize, h: usize, min: usize) {
    if min <= 1 {
        return;
    }
    let mut seen = vec![false; mask.len()];
    let mut area = Vec::new();
    let mut todo = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        area.clear();
        seen[start] = true;
        todo.push(start);
        while let Some(i) = todo.pop() {
            area.push(i);
            let (x, y) = (i % w, i / w);
            let next = [(x > 0).then(|| i - 1), (x + 1 < w).then(|| i + 1), (y > 0).then(|| i - w), (y + 1 < h).then(|| i + w)];
            for j in next.into_iter().flatten() {
                if mask[j] && !seen[j] {
                    seen[j] = true;
                    todo.push(j);
                }
            }
        }
        if area.len() < min {
            area.iter().for_each(|&i| mask[i] = false);
        }
    }
}

/// Directions along pixel edges (y down), in clockwise order.
const DIRS: [(i64, i64); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// The outlines of `mask`'s areas, inside on the right (holes run the other way round), as a
/// simplified, smoothed path.
fn outline_path(mask: &[bool], w: usize, h: usize, tolerance: f64) -> BezPath {
    let vw = w + 1;
    // Each pixel corner's outgoing edges, a bit per direction: two where areas touch diagonally.
    let mut out = vec![0u8; vw * (h + 1)];
    let inside = |x: i64, y: i64| x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h && mask[y as usize * w + x as usize];
    for y in 0..h {
        for x in 0..w {
            if !mask[y * w + x] {
                continue;
            }
            let (xi, yi) = (x as i64, y as i64);
            // Top, right, bottom and left sides facing outside: (start corner, direction).
            let sides = [
                ((x, y), 0, inside(xi, yi - 1)),
                ((x + 1, y), 1, inside(xi + 1, yi)),
                ((x + 1, y + 1), 2, inside(xi, yi + 1)),
                ((x, y + 1), 3, inside(xi - 1, yi)),
            ];
            for ((cx, cy), d, covered) in sides {
                if !covered {
                    out[cy * vw + cx] |= 1 << d;
                }
            }
        }
    }
    let mut path = BezPath::new();
    // The first corner left in scan order has one edge out, so a loop ends where it starts.
    for start in 0..out.len() {
        while out[start] != 0 {
            let ring = follow(&mut out, vw, start);
            smooth_into(&mut path, &simplify(&ring, tolerance));
        }
    }
    path
}

/// The corners of the loop of edges from `start`, taking a right turn where two edges go on.
fn follow(out: &mut [u8], vw: usize, start: usize) -> Vec<Point> {
    let mut ring = Vec::new();
    let (mut at, mut d) = (start, out[start].trailing_zeros() as usize);
    let mut last = usize::MAX;
    loop {
        out[at] &= !(1 << d);
        if d != last {
            ring.push(Point::new((at % vw) as f64, (at / vw) as f64));
            last = d;
        }
        let (dx, dy) = DIRS[d];
        at = ((at / vw) as i64 + dy) as usize * vw + ((at % vw) as i64 + dx) as usize;
        if at == start || out[at] == 0 {
            break;
        }
        let right = (d + 1) % 4;
        d = if out[at] & (1 << right) != 0 { right } else { out[at].trailing_zeros() as usize };
    }
    // The start is no corner when the loop comes back into it going the same way.
    if ring.len() > 1 && last == out_dir_at_start(&ring) {
        ring.remove(0);
    }
    ring
}

/// The direction the loop leaves its first corner in.
fn out_dir_at_start(ring: &[Point]) -> usize {
    let v = ring[1] - ring[0];
    DIRS.iter().position(|&(dx, dy)| (dx as f64 * v.x + dy as f64 * v.y) > 0.0).unwrap_or(usize::MAX)
}

/// `ring` with the points within `tol` of the line through their neighbours kept dropped
/// (Douglas–Peucker on a closed loop, split at the point farthest from its first).
fn simplify(ring: &[Point], tol: f64) -> Vec<Point> {
    if ring.len() < 4 {
        return ring.to_vec();
    }
    let far = (1..ring.len()).max_by(|a, b| (ring[*a] - ring[0]).hypot2().total_cmp(&(ring[*b] - ring[0]).hypot2())).unwrap_or(1);
    let mut keep = vec![false; ring.len()];
    keep[0] = true;
    keep[far] = true;
    let mut spans = vec![(0, far), (far, ring.len())];
    while let Some((a, b)) = spans.pop() {
        let (p, q) = (ring[a], ring[b % ring.len()]);
        let off = |i: usize| distance_to_line(ring[i], p, q);
        if let Some(m) = (a + 1..b).max_by(|x, y| off(*x).total_cmp(&off(*y)))
            && off(m) > tol
        {
            keep[m] = true;
            spans.push((a, m));
            spans.push((m, b));
        }
    }
    ring.iter().zip(keep).filter_map(|(p, k)| k.then_some(*p)).collect()
}

fn distance_to_line(p: Point, a: Point, b: Point) -> f64 {
    let (ab, ap) = (b - a, p - a);
    let len = ab.hypot();
    if len < 1e-12 { ap.hypot() } else { (ab.x * ap.y - ab.y * ap.x).abs() / len }
}

/// Add `ring` to `path` as a closed loop: a corner whose bend is gentle becomes a curve through
/// the middles of its sides; sharper ones stay corners.
fn smooth_into(path: &mut BezPath, ring: &[Point]) {
    let m = ring.len();
    if m < 3 {
        return;
    }
    let at = |i: usize| ring[i % m];
    let mid = |i: usize| at(i).midpoint(at(i + 1));
    let smooth: Vec<bool> = (0..m)
        .map(|i| {
            let (a, b) = (at(i) - at(i + m - 1), at(i + 1) - at(i));
            let len = a.hypot() * b.hypot();
            len > 1e-12 && (a.x * b.x + a.y * b.y) / len > CORNER_COS
        })
        .collect();
    let start = if smooth[0] { mid(m - 1) } else { ring[0] };
    path.move_to(start);
    for i in 0..m {
        if smooth[i] {
            path.quad_to(at(i), mid(i));
            continue;
        }
        if i > 0 {
            path.line_to(at(i));
        }
        if i + 1 < m && smooth[i + 1] {
            path.line_to(mid(i));
        }
    }
    path.close_path();
}
