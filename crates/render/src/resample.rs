//! Images drawn smaller than their pixels, on the canvas and in exports: each device pixel is the
//! average of the image area it covers, wherever the image falls between pixels (the reference
//! tool's exports; sampling the image at pixel centres instead keeps every edge and fine line
//! aliased, and a copy scaled down first then shifted a fraction of a pixel comes out blurred).
//! Past its edges the image extends its edge pixels, as the pattern it replaces does.

use tiny_skia::{IntRect, Pixmap, Rect, Transform};

/// The most weights the two passes may work through (the image pixels each device column averages
/// times those each device row does), so one huge image shown small doesn't hold up an export:
/// past it the image is sampled as before.
const MAX_WORK: u64 = 1 << 28;

/// `src` (premultiplied) as it shows over device area `area` under `m` (image pixels → device),
/// averaged per device pixel; its pixel (0, 0) lies at the area's top-left. Each pixel averages
/// only the part of it inside `clip` (the shape the image fills, in device pixels), so where the
/// shape's edge cuts a pixel, its antialiasing alone fades it (once, not again for the image).
/// `None` unless `m` is axis-aligned and makes the image smaller along both axes.
pub(crate) fn area_averaged(src: &Pixmap, m: Transform, area: IntRect, clip: Rect) -> Option<Pixmap> {
    let ((sx, tx), (sy, ty)) = straight(m)?;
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

/// The scale and shift along each axis of `m` when it turns nothing; `None` too where it squeezes an
/// axis to nothing.
fn straight(m: Transform) -> Option<((f64, f64), (f64, f64))> {
    let axis = |s: f32, t: f32| (s.abs() > 1e-6 && s.is_finite() && t.is_finite()).then(|| (f64::from(s), f64::from(t)));
    if m.kx.abs() < 1e-6 && m.ky.abs() < 1e-6 { axis(m.sx, m.tx).zip(axis(m.sy, m.ty)) } else { None }
}

/// Whether [`system`] can draw an image placed by `m`: it turns nothing.
pub(crate) fn takes(m: Transform) -> bool {
    straight(m).is_some()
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

/// `src` over device area `area` under `m`, as an app that draws with the system's graphics shows an
/// image, larger or smaller; `None` where `m` turns it. Measured on what such exports hold:
///
/// - an image shown at half its size or less is first halved, two by two pixels averaged (down to a
///   whole level), until it isn't;
/// - of one with transparency shown at a whole fraction of its size, a third say, what that leaves
///   is drawn unblended: each pixel shows the one under its middle;
/// - another still shown smaller is scaled to the next whole number of pixels ([`resized`]), as Core
///   Graphics does at high quality: across, to whole levels, then down;
/// - what that leaves, a fraction of a pixel or an enlargement, blends neighbours by [`BLENDS`].
///
/// The image ends where its own edge cuts a pixel; not again where the edge of `clip` (the shape it
/// fills, in device pixels) does, which fades it once already. One that `goes_on` shows its edge pixels
/// past its edge instead, for a stroke round the box it covers.
pub(crate) fn system(src: &Pixmap, m: Transform, area: IntRect, clip: Rect, goes_on: bool) -> Option<Pixmap> {
    let ((mut sx, tx), (mut sy, ty)) = straight(m)?;
    let (shown_x, shown_y) = (sx * f64::from(src.width()), sy * f64::from(src.height()));
    let fraction = |s: f64, len: u32| ((1.0 / s.abs()).round() * s.abs() - 1.0).abs() * f64::from(len) < 0.01;
    let see_through = || src.data().as_chunks::<4>().0.iter().any(|p| p[3] < 255);
    let whole = fraction(sx, src.width()) && fraction(sy, src.height());
    // The half drawn from, with its share of the layers' budget: none is held where none is made.
    let mut half: Option<(Pixmap, crate::layer_budget::Held)> = None;
    loop {
        let from = half.as_ref().map_or(src, |(p, _)| p);
        let (w, h) = (from.width(), from.height());
        // By the whole pixels it takes: 405 at half its size take 203.
        let more = |s: f64, len: u32| (s.abs() * f64::from(len) - 1e-3).ceil() > f64::from(len) / 2.0;
        if more(sx, w) || more(sy, h) || w < 2 || h < 2 {
            break;
        }
        let held = crate::layer_budget::Held::take(w.div_ceil(2), h.div_ceil(2), 1)?;
        let next = halved(from)?;
        sx *= f64::from(w) / f64::from(next.width());
        sy *= f64::from(h) / f64::from(next.height());
        half = Some((next, held));
    }
    let src = half.as_ref().map_or(src, |(p, _)| p);
    let _drawn = crate::layer_budget::Held::take(area.width(), area.height(), 1)?;
    let (cols, wide) = scaled_axis((area.x(), area.width() as usize), (tx, sx), src.width() as usize)?;
    let (rows, high) = scaled_axis((area.y(), area.height() as usize), (ty, sy), src.height() as usize)?;
    let (mut cols, mut rows) = (cols, rows);
    let small = scaled(src, (&mut cols, wide), (&mut rows, high), &|| whole && see_through())?;
    let small = small.as_ref().map_or(src, |(p, _)| p);
    if !goes_on {
        end_at(&mut cols, area.x(), (clip.left().into(), clip.right().into()), (tx, tx + shown_x));
        end_at(&mut rows, area.y(), (clip.top().into(), clip.bottom().into()), (ty, ty + shown_y));
    }
    weighted(small, &cols, &rows)
}

/// `src` averaged two by two pixels, down to a whole level; an odd last row or column is averaged alone.
fn halved(src: &Pixmap) -> Option<Pixmap> {
    let row = src.width() as usize * 4;
    let mut out = Pixmap::new(src.width().div_ceil(2), src.height().div_ceil(2))?;
    let line = out.width() as usize * 4;
    for (two, line) in src.data().chunks(row * 2).zip(out.data_mut().chunks_exact_mut(line)) {
        let (above, below) = two.split_at(row);
        let below = if below.is_empty() { above } else { below };
        for ((a, b), o) in above.chunks(8).zip(below.chunks(8)).zip(line.chunks_exact_mut(4)) {
            let pair = |p: &[u8], c: usize| p.get(c).map_or(0, |l| u16::from(*l) + u16::from(*p.get(c + 4).unwrap_or(l)));
            for (c, o) in o.iter_mut().enumerate() {
                *o = u8::try_from((pair(a, c) + pair(b, c)) / 4).unwrap_or(u8::MAX);
            }
        }
    }
    Some(out)
}

/// `spans`, of the device pixels from `start`, faded by how much of each one's part inside `clip`
/// lies between the image's `ends`.
fn end_at(spans: &mut [Span], start: i32, clip: (f64, f64), ends: (f64, f64)) {
    let ends = (ends.0.min(ends.1), ends.0.max(ends.1));
    for (i, span) in spans.iter_mut().enumerate() {
        let d = f64::from(start) + i as f64;
        let (from, to) = (d.max(clip.0), (d + 1.0).min(clip.1));
        let (from, to) = if to > from { (from, to) } else { (d, d + 1.0) };
        let share = ((to.min(ends.1) - from.max(ends.0)) / (to - from)).clamp(0.0, 1.0);
        // Short of whole by rounding alone.
        if share < 0.999 {
            span.weights.iter_mut().for_each(|w| *w *= share as f32);
        }
    }
}

/// How much of the next pixel shows between two, by eighths of the way to it: the system blends in
/// these steps.
const BLENDS: [f64; 9] = [0.0, 0.0625, 0.125, 0.25, 0.5, 0.75, 0.875, 0.9375, 1.0];

/// For `n` device pixels from `start`, the pixels each shows along an axis of an image `len` pixels
/// long, whose pixel `u` lies at `t + u * s` (device), once it is scaled to the whole number of
/// pixels also returned: [`BLENDS`] of two neighbours. Past the image its edge pixels show. `None`
/// where there is nothing to weigh, or too much.
fn scaled_axis((start, n): (i32, usize), (t, s): (f64, f64), len: usize) -> Option<(Vec<Span>, usize)> {
    len.checked_sub(1)?;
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
            let next = BLENDS.get(eighth).copied().unwrap_or(0.0) as f32;
            let (mut first, mut weights) = match next {
                0.0 => (one, vec![1.0]),
                1.0 => (one + 1, vec![1.0]),
                _ => (one, vec![1.0 - next, next]),
            };
            // An image drawn mirrored reads from its other end.
            if s < 0.0 {
                first = whole - first - weights.len();
                weights.reverse();
            }
            Span { first, weights }
        })
        .collect();
    Some((spans, whole))
}

/// The part of `src`, scaled to `wide` by `high` pixels, that `cols` and `rows` show, which then
/// count from its corner; `None` inside for an image that keeps its size. With `plain` each pixel is
/// the one under its middle, unblended.
fn scaled(
    src: &Pixmap,
    (cols, wide): (&mut [Span], usize),
    (rows, high): (&mut [Span], usize),
    plain: &dyn Fn() -> bool,
) -> Option<Option<(Pixmap, crate::layer_budget::Held)>> {
    let (w, h) = (src.width() as usize, src.height() as usize);
    if wide == w && high == h {
        return Some(None);
    }
    let plain = plain();
    // What of the scaled image shows, and what each of its pixels is made of.
    let made = |shown: &mut [Span], len: usize, whole: usize| -> Option<Vec<Span>> {
        let first = shown.iter().map(|s| s.first).min()?;
        let end = shown.iter().map(|s| s.first + s.weights.len()).max()?;
        shown.iter_mut().for_each(|s| s.first -= first);
        let of = |at: usize| {
            if plain {
                return Span { first: ((at as f64 + 0.5) * len as f64 / whole as f64) as usize, weights: vec![1.0] };
            }
            let (first, weights) = resized(len, whole, at);
            Span { first, weights: weights.into_iter().map(|w| w as f32).collect() }
        };
        Some((first..end).map(of).collect())
    };
    let (across, mut down) = (made(cols, w, wide)?, made(rows, h, high)?);
    // Only the rows the second pass reads.
    let (top, end) = (down.iter().map(|s| s.first).min()?, down.iter().map(|s| s.first + s.weights.len()).max()?);
    down.iter_mut().for_each(|s| s.first -= top);
    let same = |range: std::ops::Range<usize>| range.map(|first| Span { first, weights: vec![1.0] }).collect::<Vec<_>>();
    let _held = crate::layer_budget::Held::take(across.len() as u32, (end - top) as u32, 1)?;
    let half = weighted(src, &across, &same(top..end))?;
    let held = crate::layer_budget::Held::take(across.len() as u32, down.len() as u32, 1)?;
    weighted(&half, &same(0..across.len()), &down).map(|p| Some((p, held)))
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
