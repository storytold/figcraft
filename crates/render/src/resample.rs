//! Images drawn smaller than their pixels, on the canvas and in exports: each device pixel is the
//! average of the image area it covers, wherever the image falls between pixels (the reference
//! tool's exports; sampling the image at pixel centres instead keeps every edge and fine line
//! aliased, and a copy scaled down first then shifted a fraction of a pixel comes out blurred).
//! Past its edges the image extends its edge pixels, as the pattern it replaces does.

use tiny_skia::{IntRect, Pixmap, Rect, Transform};

/// How an image shown smaller is worked out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shrink {
    /// Each device pixel the average of the image under it.
    Average,
    /// As the system's graphics (Core Graphics at high quality) scale an image: see [`system`].
    System,
}

/// The most weights the two passes may work through (the image pixels each device column averages
/// times those each device row does), so one huge image shown small doesn't hold up an export:
/// past it the image is sampled as before.
const MAX_WORK: u64 = 1 << 28;

/// `src` (premultiplied) as it shows over device area `area` under `m` (image pixels → device),
/// averaged per device pixel; its pixel (0, 0) lies at the area's top-left. Each pixel averages
/// only the part of it inside `clip` (the shape the image fills, in device pixels), so where the
/// shape's edge cuts a pixel, its antialiasing alone fades it (once, not again for the image).
/// `None` unless `m` is axis-aligned and makes the image smaller along both axes.
/// `how` [`Shrink::System`] the image is scaled as [`system`] says instead, larger too.
pub(crate) fn shrunk(src: &Pixmap, m: Transform, area: IntRect, clip: Rect, how: Shrink) -> Option<Pixmap> {
    let (sx, sy) = (f64::from(m.sx), f64::from(m.sy));
    let (tx, ty) = (f64::from(m.tx), f64::from(m.ty));
    let straight = m.kx.abs() < 1e-6 && m.ky.abs() < 1e-6;
    if !straight || !(sx.abs() > 1e-6 && sy.abs() > 1e-6) || !tx.is_finite() || !ty.is_finite() {
        return None;
    }
    if how == Shrink::System {
        return system(src, m, area);
    }
    if !(sx.abs() < 1.0 && sy.abs() < 1.0) {
        return None;
    }
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    let (dw, dh) = (area.width() as usize, area.height() as usize);
    // Bounded before any weight is worked out: each device pixel covers at most 1 / s + 2 image
    // pixels along an axis, however wide the area a caller asks for.
    let setup = |n: usize, s: f64| (n as f64) * (1.0 / s.abs() + 2.0);
    if setup(dw, sx) + setup(dh, sy) > MAX_WORK as f64 {
        return None;
    }
    let _held = crate::layer_budget::Held::take(area.width(), area.height(), 1)?;
    let cols = spans(area.x(), dw, (clip.left().into(), clip.right().into()), tx, sx, sw)?;
    let rows = spans(area.y(), dh, (clip.top().into(), clip.bottom().into()), ty, sy, sh)?;
    weighted(src, &cols, &rows)
}

/// The image whose pixel (x, y) is `src`'s pixels weighed by `cols[x]` and `rows[y]`; `None` past
/// [`MAX_WORK`].
fn weighted(src: &Pixmap, cols: &[Span], rows: &[Span]) -> Option<Pixmap> {
    let (sw, dw) = (src.width() as usize, cols.len());
    let work = |s: &[Span]| s.iter().map(|s| s.weights.len() as u64).sum::<u64>();
    if work(cols).saturating_mul(work(rows)) > MAX_WORK {
        return None;
    }
    let mut out = Pixmap::new(u32::try_from(dw).ok()?, u32::try_from(rows.len()).ok()?)?;
    let data = src.data();
    // Each device row: the image rows it covers, each averaged across into the device columns
    // and weighted in (only one device row of scratch, whatever the image's size).
    let mut acc = vec![[0.0_f32; 4]; dw];
    for (y, s) in rows.iter().enumerate() {
        acc.iter_mut().for_each(|a| *a = [0.0; 4]);
        for (k, wy) in s.weights.iter().enumerate() {
            let r = s.first + k;
            let row = data.get(r * sw * 4..(r + 1) * sw * 4)?;
            for (c, o) in cols.iter().zip(acc.iter_mut()) {
                for (j, wx) in c.weights.iter().enumerate() {
                    let px = row.get((c.first + j) * 4..(c.first + j) * 4 + 4)?;
                    let w = wx * wy;
                    for (a, v) in o.iter_mut().zip(px) {
                        *a += w * f32::from(*v);
                    }
                }
            }
        }
        let to = |v: f32| v.round().clamp(0.0, 255.0) as u8;
        let line = out.data_mut().get_mut(y * dw * 4..(y + 1) * dw * 4)?;
        for (dst, a) in line.chunks_exact_mut(4).zip(&acc) {
            let alpha = to(a[3]);
            // Premultiplied: no channel above the alpha, whatever rounding did.
            dst.copy_from_slice(&[to(a[0]).min(alpha), to(a[1]).min(alpha), to(a[2]).min(alpha), alpha]);
        }
    }
    Some(out)
}

/// The image pixels one device column (or row) shows: the first, and each one's weight.
struct Span {
    first: usize,
    weights: Vec<f32>,
}

/// For `n` device pixels from `start`, the image pixels each covers along an axis where image
/// pixel `u` lies at `t + u * s` (device): the overlap of each with the part of the pixel inside
/// `clip` (device; all of it when none is), as a share of that part. What lies past the image's
/// `len` pixels counts as its edge pixel. `None` for an empty image.
fn spans(start: i32, n: usize, clip: (f64, f64), t: f64, s: f64, len: usize) -> Option<Vec<Span>> {
    let last = len.checked_sub(1)?;
    let spans = (0..n)
        .map(|i| {
            let d = f64::from(start) + i as f64;
            let (d0, d1) = (d.max(clip.0), (d + 1.0).min(clip.1));
            let (d0, d1) = if d1 > d0 { (d0, d1) } else { (d, d + 1.0) };
            let (a, b) = ((d0 - t) / s, (d1 - t) / s);
            let (a, b) = (a.min(b), a.max(b));
            let total = b - a;
            let clamp = |u: f64| u.clamp(0.0, last as f64) as usize;
            let (first, end) = (clamp(a.floor()), clamp(b.ceil() - 1.0));
            let mut weights = vec![0.0_f32; end - first + 1];
            // What lies before the image goes to its first pixel and past it to its last, each
            // in one share; each image pixel in between takes its own overlap.
            let mut add = |at: usize, w: f64| {
                if let Some(slot) = at.checked_sub(first).and_then(|k| weights.get_mut(k)) {
                    *slot += (w.max(0.0) / total) as f32;
                }
            };
            add(first, b.min(0.0) - a);
            add(end, b - a.max(len as f64));
            let (lo, hi) = (a.max(0.0), b.min(len as f64));
            let mut u = lo.floor();
            while u < hi {
                add(u as usize, hi.min(u + 1.0) - lo.max(u));
                u += 1.0;
            }
            Span { first, weights }
        })
        .collect();
    Some(spans)
}

/// `src` over device area `area` under `m` (straight), as Core Graphics scales an image at high
/// quality. Measured on what it draws:
///
/// - an image shown at half its size or less is first halved, two by two pixels averaged, until it
///   isn't;
/// - one still shown smaller is scaled to the next whole number of pixels ([`resized`]);
/// - what that leaves, a fraction of a pixel or an enlargement, blends neighbours by [`BLENDS`].
fn system(src: &Pixmap, m: Transform, area: IntRect) -> Option<Pixmap> {
    let (mut sx, mut sy) = (f64::from(m.sx), f64::from(m.sy));
    // The half drawn from, with its share of the layers' budget: none is held where none is made.
    let mut half: Option<(Pixmap, crate::layer_budget::Held)> = None;
    loop {
        let from = half.as_ref().map_or(src, |(p, _)| p);
        let (w, h) = (from.width(), from.height());
        if sx.abs() > 0.5 || sy.abs() > 0.5 || w < 2 || h < 2 {
            break;
        }
        let held = crate::layer_budget::Held::take(w / 2, h / 2, 1)?;
        let next = halved(from)?;
        sx *= f64::from(w) / f64::from(next.width());
        sy *= f64::from(h) / f64::from(next.height());
        half = Some((next, held));
    }
    let src = half.as_ref().map_or(src, |(p, _)| p);
    let _drawn = crate::layer_budget::Held::take(area.width(), area.height(), 1)?;
    let cols = system_spans(area.x(), area.width() as usize, f64::from(m.tx), sx, src.width() as usize)?;
    let rows = system_spans(area.y(), area.height() as usize, f64::from(m.ty), sy, src.height() as usize)?;
    weighted(src, &cols, &rows)
}

/// `src` averaged two by two pixels; an odd last row or column is left out.
fn halved(src: &Pixmap) -> Option<Pixmap> {
    let row = src.width() as usize * 4;
    let mut out = Pixmap::new(src.width() / 2, src.height() / 2)?;
    let line = out.width() as usize * 4;
    for (two, line) in src.data().chunks_exact(row * 2).zip(out.data_mut().chunks_exact_mut(line)) {
        let (above, below) = two.split_at(row);
        for ((a, b), o) in above.chunks_exact(8).zip(below.chunks_exact(8)).zip(line.chunks_exact_mut(4)) {
            let pair = |p: &[u8], c: usize| p.get(c).zip(p.get(c + 4)).map_or(0, |(l, r)| u16::from(*l) + u16::from(*r));
            for (c, o) in o.iter_mut().enumerate() {
                *o = u8::try_from((pair(a, c) + pair(b, c) + 2) / 4).unwrap_or(u8::MAX);
            }
        }
    }
    Some(out)
}

/// How much of the next pixel shows between two, by eighths of the way to it: the system blends in
/// these steps.
const BLENDS: [f64; 9] = [0.0, 0.0625, 0.125, 0.25, 0.5, 0.75, 0.875, 0.9375, 1.0];

/// For `n` device pixels from `start`, the image pixels each shows along an axis where image pixel
/// `u` lies at `t + u * s` (device), as [`system`] says. Past the image its edge pixels show.
/// `None` where there is nothing to weigh, or too much.
fn system_spans(start: i32, n: usize, t: f64, s: f64, len: usize) -> Option<Vec<Span>> {
    let last = len.checked_sub(1)?;
    let shown = s.abs() * len as f64;
    if !(shown.is_finite() && t.is_finite()) || n as f64 * (4.0 / s.abs() + 4.0) > MAX_WORK as f64 {
        return None;
    }
    // The size the image is scaled to first; a hair over a whole one is rounding.
    let whole = ((shown - 1e-3).ceil().max(1.0) as usize).min(len);
    let from = if s < 0.0 { t - shown } else { t };
    let spans = (0..n)
        .map(|i| {
            let at = (f64::from(start) + i as f64 + 0.5 - from) * (whole as f64 / shown) - 0.5;
            let at = at.clamp(0.0, (whole - 1) as f64);
            let (one, eighth) = (at as usize, (at.fract() * 8.0).round() as usize);
            let next = BLENDS.get(eighth).copied().unwrap_or(0.0);
            let mut shows: Vec<(usize, f64)> = Vec::new();
            for (pixel, share) in [(one, 1.0 - next), (one + 1, next)] {
                if share > 0.0 {
                    let (first, weights) = resized(len, whole, pixel);
                    shows.extend(weights.iter().enumerate().map(|(k, w)| (first + k, w * share)));
                }
            }
            // An image drawn mirrored reads from its other end.
            let place = |u: usize| if s < 0.0 { last - u.min(last) } else { u.min(last) };
            let first = shows.iter().map(|(u, _)| place(*u)).min().unwrap_or(0);
            let end = shows.iter().map(|(u, _)| place(*u)).max().unwrap_or(first);
            let mut weights = vec![0.0_f32; end - first + 1];
            for (u, w) in shows {
                if let Some(slot) = weights.get_mut(place(u) - first) {
                    *slot += w as f32;
                }
            }
            Span { first, weights }
        })
        .collect();
    Some(spans)
}

/// The first of `len` pixels that pixel `at` of the `whole` they are scaled down to shows, and the
/// weight of each from there. The first and the last pixels of both lie on each other, and the
/// weights are a Lanczos curve's of two lobes, as wide as the reduction; the nearest pixel weighs
/// as if it lay right on the one drawn.
fn resized(len: usize, whole: usize, at: usize) -> (usize, Vec<f64>) {
    if whole >= len {
        return (at, vec![1.0]);
    }
    let last = (len - 1) as f64;
    let reach = if whole > 1 { last / (whole - 1) as f64 } else { len as f64 };
    let middle = if whole > 1 { at as f64 * reach } else { last / 2.0 };
    let sinc = |x: f64| if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
    let nearest = (middle - 0.5).ceil();
    let (from, to) = ((middle - 2.0 * reach).ceil(), (middle + 2.0 * reach).floor());
    let first = from.max(0.0) as usize;
    let end = to.min(last) as usize;
    let mut weights = vec![0.0; end - first + 1];
    let mut u = from;
    while u <= to {
        let off = if u == nearest { 0.0 } else { (u - middle) / reach };
        // Past the image its edge pixels show.
        if let Some(slot) = weights.get_mut(u.clamp(0.0, last) as usize - first) {
            *slot += sinc(off) * sinc(off / 2.0);
        }
        u += 1.0;
    }
    let sum: f64 = weights.iter().sum();
    weights.iter_mut().for_each(|w| *w /= sum);
    (first, weights)
}
