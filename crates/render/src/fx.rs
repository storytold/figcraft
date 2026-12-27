//! Raster effects on premultiplied RGBA8 pixmaps: blur (3× box ≈ Gaussian), dilate/erode (spread),
//! alpha extraction and tinting.

use tiny_skia::Pixmap;

/// Box radii for three passes approximating a Gaussian of `sigma` (Kovesi).
fn box_sizes(sigma: f64) -> [usize; 3] {
    let n = 3.0;
    let w_ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i64;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - n * (wl * wl) as f64 - 4.0 * n * wl as f64 - 3.0 * n) / (-4.0 * wl as f64 - 4.0);
    let m = m_ideal.round() as i64;
    let r = |i: i64| -> usize {
        let w = if i < m { wl } else { wu };
        ((w.max(1) - 1) / 2) as usize
    };
    [r(0), r(1), r(2)]
}

/// Pixmaps from this many pixels blur and transpose in parallel (desktop).
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_PIXELS: usize = 1 << 16;

/// Whether `pixels` go across rayon: large pixmaps, and only from outside its pool. A blur on a
/// pool thread (a band of `render_view`) is already one of several running in parallel.
#[cfg(not(target_arch = "wasm32"))]
fn parallel(pixels: usize) -> bool {
    pixels >= PARALLEL_PIXELS && rayon::current_thread_index().is_none()
}

/// Rows (or transposed columns) per parallel job.
const ROWS_PER_JOB: usize = 16;

/// Run `job` on matching chunks of ROWS_PER_JOB rows of `src` and `dst` (`w` pixels each), in
/// parallel for large pixmaps on desktop (see [`parallel`]).
fn row_jobs(src: &[[u8; 4]], dst: &mut [[u8; 4]], w: usize, job: impl Fn(&[[u8; 4]], &mut [[u8; 4]]) + Sync + Send) {
    let n = w.saturating_mul(ROWS_PER_JOB).max(1);
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(dst.len()) {
        use rayon::prelude::*;
        src.par_chunks(n).zip(dst.par_chunks_mut(n)).for_each(|(s, d)| job(s, d));
        return;
    }
    src.chunks(n).zip(dst.chunks_mut(n)).for_each(|(s, d)| job(s, d));
}

/// Run `job(first row, its pixels)` on each run of ROWS_PER_JOB rows of `dst` (`w` pixels a row,
/// 4 bytes a pixel), in parallel for large pixmaps on desktop (see [`parallel`]).
pub(crate) fn rows_mut(dst: &mut [u8], w: usize, job: impl Fn(usize, &mut [u8]) + Sync + Send) {
    let n = w.saturating_mul(4 * ROWS_PER_JOB).max(1);
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(dst.len() / 4) {
        use rayon::prelude::*;
        dst.par_chunks_mut(n).enumerate().for_each(|(i, d)| job(i * ROWS_PER_JOB, d));
        return;
    }
    dst.chunks_mut(n).enumerate().for_each(|(i, d)| job(i * ROWS_PER_JOB, d));
}

/// Division by a box's width `d` as a multiply and a shift, exact for every sum of `d` bytes (at
/// most 255 × `d`, under `2^n` for `n` = 8 + ⌈log₂ d⌉): with `m` = ⌈2^(n + ⌈log₂ d⌉) / d⌉, the
/// product overshoots the quotient by less than 1/d, which never reaches the next whole number.
/// A divide per channel per pixel took about a third of a blur's time on one thread.
#[derive(Clone, Copy)]
struct ByWidth {
    m: u64,
    shift: u32,
}

impl ByWidth {
    /// `None` for widths whose products could pass 64 bits (over 2^23 pixels: no box is that wide).
    fn new(d: u32) -> Option<ByWidth> {
        let log = u32::BITS - d.checked_sub(1)?.leading_zeros();
        if log > 23 {
            return None;
        }
        let shift = 8 + 2 * log;
        Some(ByWidth { m: (1u64 << shift).div_ceil(u64::from(d)), shift })
    }

    fn of(self, sum: u32) -> u8 {
        ((u64::from(sum) * self.m) >> self.shift) as u8
    }
}

/// One row box-blurred by radius `r` (transparent past its ends) into `dst`, the same length.
fn box_blur_row(src: &[[u8; 4]], dst: &mut [[u8; 4]], r: usize) {
    if r == 0 {
        dst.copy_from_slice(src);
        return;
    }
    let div = (2 * r + 1) as u32;
    match ByWidth::new(div) {
        Some(by) => box_sums(src, dst, r, |a| by.of(a)),
        None => box_sums(src, dst, r, |a| (a / div) as u8),
    }
}

/// [`box_blur_row`] with each window's sum divided by its width by `quotient`.
fn box_sums(src: &[[u8; 4]], dst: &mut [[u8; 4]], r: usize, quotient: impl Fn(u32) -> u8) {
    let mut acc = [0u32; 4];
    for p in src.iter().take(r + 1) {
        for (a, c) in acc.iter_mut().zip(p) {
            *a += u32::from(*c);
        }
    }
    for (x, d) in dst.iter_mut().enumerate() {
        *d = acc.map(&quotient);
        if let Some(p) = src.get(x + r + 1) {
            for (a, c) in acc.iter_mut().zip(p) {
                *a += u32::from(*c);
            }
        }
        if let Some(p) = x.checked_sub(r).and_then(|i| src.get(i)) {
            for (a, c) in acc.iter_mut().zip(p) {
                *a = a.saturating_sub(u32::from(*c));
            }
        }
    }
}

/// Box-blur each `w`-pixel row of `src` by each of `radii` in turn into `dst`. A row is blurred
/// through all passes while it is in cache; a transparent row stays transparent.
fn box_blur_rows(src: &[[u8; 4]], dst: &mut [[u8; 4]], w: usize, radii: [usize; 3]) {
    if w == 0 {
        return;
    }
    row_jobs(src, dst, w, |s, d| {
        let mut t = vec![[0u8; 4]; w];
        for (s, d) in s.chunks(w).zip(d.chunks_mut(w)) {
            if s.iter().all(|p| *p == [0; 4]) {
                d.fill([0; 4]);
                continue;
            }
            let t = t.get_mut(..s.len()).unwrap_or_default();
            box_blur_row(s, d, radii[0]);
            box_blur_row(d, t, radii[1]);
            box_blur_row(t, d, radii[2]);
        }
    });
}

/// `src` (`w` × `h` pixels) transposed into `dst` (`h` × `w`), a block of columns at a time.
fn transpose(src: &[[u8; 4]], dst: &mut [[u8; 4]], w: usize, h: usize) {
    if w == 0 || h == 0 {
        return;
    }
    // Job `i` writes rows `x0..` of `dst` (ROWS_PER_JOB of them): columns `x0..` of `src`.
    let job = |(i, d): (usize, &mut [[u8; 4]])| {
        let (x0, cols) = (i * ROWS_PER_JOB, d.len() / h);
        for (y, row) in src.chunks(w).enumerate() {
            let Some(part) = row.get(x0..x0 + cols) else { continue };
            for (k, p) in part.iter().enumerate() {
                if let Some(o) = d.get_mut(k * h + y) {
                    *o = *p;
                }
            }
        }
    };
    let n = h * ROWS_PER_JOB;
    #[cfg(not(target_arch = "wasm32"))]
    if parallel(dst.len()) {
        use rayon::prelude::*;
        dst.par_chunks_mut(n).enumerate().for_each(job);
        return;
    }
    dst.chunks_mut(n).enumerate().for_each(job);
}

/// The largest blur standard deviation drawn (pixels): far wider than any layer (at most 16,384
/// pixels a side), so wider blurs look the same (everything averages out to nothing). The box
/// passes cost the same at any radius, so the documented blur radii (up to 10,000 units) draw
/// in full at any zoom.
pub const MAX_SIGMA: f64 = 1_000_000.0;

/// Gaussian-like blur of the whole pixmap with standard deviation `sigma` (pixels): three box
/// passes along the rows, then three down the columns (as rows of the transposed pixmap).
pub fn blur(p: &mut Pixmap, sigma: f64) {
    if !(sigma.is_finite() && sigma > 0.3) {
        return;
    }
    let sigma = sigma.min(MAX_SIGMA);
    let (w, h) = (p.width() as usize, p.height() as usize);
    let radii = box_sizes(sigma);
    let n = p.data().len() / 4;
    let mut a = vec![[0u8; 4]; n];
    let mut b = vec![[0u8; 4]; n];
    box_blur_rows(p.data().as_chunks::<4>().0, &mut a, w, radii);
    transpose(&a, &mut b, w, h);
    box_blur_rows(&b, &mut a, h, radii);
    transpose(&a, p.data_mut().as_chunks_mut::<4>().0, h, w);
}

/// How much each channel counts for a colour's grey, by the two standards in use.
pub(crate) const REC_601: [f32; 3] = [0.299, 0.587, 0.114];
pub(crate) const REC_709: [f32; 3] = [0.2126, 0.7152, 0.0722];

/// Moves each colour away from its grey (by `luma`) by `s`: 1 leaves it, 0 is that grey. Alpha
/// stays, and no channel leaves its range.
pub(crate) fn saturate(p: &mut Pixmap, s: f32, luma: [f32; 3]) {
    if (s - 1.0).abs() < 1e-3 {
        return;
    }
    let w = p.width() as usize;
    rows_mut(p.data_mut(), w, |_, rows| {
        for px in rows.as_chunks_mut::<4>().0 {
            let [r, g, b, a] = px.map(f32::from);
            let grey = luma[0] * r + luma[1] * g + luma[2] * b;
            // Premultiplied: a channel is at most its alpha.
            let [r, g, b] = [r, g, b].map(|c| (grey + s * (c - grey)).round().clamp(0.0, a) as u8);
            *px = [r, g, b, px[3]];
        }
    });
}

/// The deviation (pixels) from which such an app blurs a backdrop at half its size, and
/// the widest one drawn before halving again: a deviation so many small pixels wide has no detail
/// left that a smaller size would lose.
const HALVED_FROM: f64 = 9.0;
const HALVED_AGAIN_FROM: f64 = 40.0;

/// Blur the backdrop `p` as an app that draws with the system's graphics exports it: a Gaussian of deviation `sigma` pixels,
/// drawn on fewer pixels where it is wide. `origin`: a point of the layer, `pad` pixels less each
/// way than on `p`, that the larger pixels line up with, so every part of a render draws the same.
pub(crate) fn system_blur(p: &mut Pixmap, sigma: f64, origin: (f64, f64), pad: u32) {
    if !(sigma.is_finite() && sigma > 0.1 && origin.0.is_finite() && origin.1.is_finite()) {
        return;
    }
    let mut k = 1u32;
    let sigma = sigma.min(MAX_SIGMA);
    while sigma / f64::from(k) >= if k == 1 { HALVED_FROM } else { HALVED_AGAIN_FROM } {
        k *= 2;
    }
    if k == 1 {
        return gaussian(p, sigma);
    }
    let (w, h) = (p.width(), p.height());
    // Pixels of `p` before the first whole larger one.
    let lead = |v: f64| {
        let first = (v + f64::from(pad)).floor().rem_euclid(f64::from(k)) as u32;
        (k - first) % k
    };
    let (ox, oy) = (lead(origin.0), lead(origin.1));
    let Some(mut low) = Pixmap::new((w + ox).div_ceil(k) + 1, (h + oy).div_ceil(k) + 1) else { return };
    let (lw, step) = (low.width() as usize, k as usize);
    let src = p.data().as_chunks::<4>().0;
    // Of the block of `step` pixels that larger pixel `v` is: those of the `n` in it, and how many of
    // it lie before the first and past the last, which stand for them.
    let block = |v: usize, lead: u32, n: u32| {
        let (from, n) = ((v * step) as i64 - i64::from(lead), i64::from(n));
        let to = from + step as i64;
        let (a, b) = (from.clamp(0, n), to.clamp(0, n));
        (a as usize..b as usize, (to.min(0) - from.min(0)) as u64, (to.max(n) - from.max(n)) as u64)
    };
    let columns: Vec<_> = (0..lw).map(|x| block(x, ox, w)).collect();
    let mut sums = vec![[0u64; 4]; lw];
    let add = |sums: &mut [[u64; 4]], line: usize, times: u64| {
        let line = src.get(line * w as usize..(line + 1) * w as usize).unwrap_or_default();
        for (sum, (within, before, after)) in sums.iter_mut().zip(&columns) {
            let ends = [(line.first(), *before), (line.last(), *after)];
            let inside = line.get(within.clone()).unwrap_or_default().iter().map(|px| (Some(px), 1));
            for (px, n) in inside.chain(ends).filter_map(|(px, n)| Some((px?, n * times))) {
                sum.iter_mut().zip(px).for_each(|(s, v)| *s += u64::from(*v) * n);
            }
        }
    };
    let all = u64::from(k) * u64::from(k);
    for (y, row) in low.data_mut().as_chunks_mut::<4>().0.chunks_mut(lw).enumerate() {
        sums.fill([0; 4]);
        let (within, before, after) = block(y, oy, h);
        for (line, times) in within.map(|l| (l, 1)).chain([(0, before), (h as usize - 1, after)]).filter(|l| l.1 > 0) {
            add(&mut sums, line, times);
        }
        for (out, sum) in row.iter_mut().zip(&sums) {
            *out = sum.map(|s| ((s + all / 2) / all) as u8);
        }
    }
    gaussian(&mut low, sigma / f64::from(k));
    let small = low.data().as_chunks::<4>().0;
    let lh = low.height() as usize;
    // Between the middles of the small pixels, in a line.
    let at = |v: usize, lead: u32| {
        let c = ((v as f64 + f64::from(lead) + 0.5) / f64::from(k) - 0.5).max(0.0);
        (c.floor() as usize, c.fract() as f32)
    };
    let n = w as usize;
    rows_mut(p.data_mut(), n, |y0, rows| {
        for (dy, row) in rows.chunks_mut(n * 4).enumerate() {
            let (y, fy) = at(y0 + dy, oy);
            let line = |y: usize| small.get(y.min(lh - 1) * lw..).unwrap_or_default();
            let (top, bottom) = (line(y), line(y + 1));
            for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, fx) = at(x, ox);
                let px = |l: &[[u8; 4]], x: usize| l.get(x.min(lw - 1)).copied().unwrap_or_default().map(f32::from);
                let (a, b, c, d) = (px(top, x), px(top, x + 1), px(bottom, x), px(bottom, x + 1));
                *out = std::array::from_fn(|i| {
                    let (up, down) = (a[i] + (b[i] - a[i]) * fx, c[i] + (d[i] - c[i]) * fx);
                    (up + (down - up) * fy).round() as u8
                });
            }
        }
    });
}

/// A true Gaussian of deviation `sigma` pixels over the whole pixmap, cut off at three of them.
/// Nothing lies past its edges.
fn gaussian(p: &mut Pixmap, sigma: f64) {
    let reach = (sigma * 3.0).ceil() as usize;
    let weights: Vec<f32> = (0..=2 * reach).map(|i| (-0.5 * ((i as f64 - reach as f64) / sigma).powi(2)).exp() as f32).collect();
    let sum: f32 = weights.iter().sum();
    let weights: Vec<f32> = weights.iter().map(|w| w / sum).collect();
    let (w, h) = (p.width() as usize, p.height() as usize);
    let rows = |src: &[[u8; 4]], dst: &mut [[u8; 4]], w: usize| {
        row_jobs(src, dst, w, |s, d| {
            let mut wide = vec![[0.0_f32; 4]; w + 2 * reach];
            for (s, d) in s.chunks(w).zip(d.chunks_mut(w)) {
                wide.iter_mut().skip(reach).zip(s).for_each(|(to, from)| *to = from.map(f32::from));
                for (under, out) in wide.windows(weights.len()).zip(d) {
                    let mut at = [0.0_f32; 4];
                    for (px, k) in under.iter().zip(&weights) {
                        at.iter_mut().zip(px).for_each(|(a, v)| *a += v * k);
                    }
                    *out = at.map(|v| v.round().clamp(0.0, 255.0) as u8);
                }
            }
        });
    };
    let mut a = vec![[0u8; 4]; w * h];
    let mut b = vec![[0u8; 4]; w * h];
    rows(p.data().as_chunks::<4>().0, &mut a, w);
    transpose(&a, &mut b, w, h);
    rows(&b, &mut a, h);
    transpose(&a, p.data_mut().as_chunks_mut::<4>().0, h, w);
}

/// For each `x`, the largest (`grow`) or smallest value of `src` over `x - r ..= x + r` (clipped
/// to its ends) into `out`, in constant time per value whatever `r` (van Herk / Gil-Werman: the
/// window spans at most two blocks of `2r + 1`, from the running extremes within each block).
/// `scratch` holds the working lines.
fn window_extremes(src: &[u8], out: &mut [u8], r: usize, grow: bool, scratch: &mut [Vec<u8>; 3]) {
    let op = |a: u8, b: u8| if grow { a.max(b) } else { a.min(b) };
    // Past the ends: the value that changes nothing (the window is clipped there).
    let id = if grow { 0 } else { 255 };
    let [pad, fwd, back] = scratch;
    pad.clear();
    pad.resize(r, id);
    pad.extend_from_slice(src);
    pad.resize(src.len() + 2 * r, id);
    let k = 2 * r + 1;
    fwd.clear();
    for block in pad.chunks(k) {
        let mut m = id;
        fwd.extend(block.iter().map(|v| {
            m = op(m, *v);
            m
        }));
    }
    back.clear();
    back.resize(pad.len(), id);
    for (block, b) in pad.chunks(k).zip(back.chunks_mut(k)) {
        let mut m = id;
        for (v, o) in block.iter().zip(b.iter_mut()).rev() {
            m = op(m, *v);
            *o = m;
        }
    }
    for (x, o) in out.iter_mut().enumerate() {
        *o = op(back.get(x).copied().unwrap_or(id), fwd.get(x + 2 * r).copied().unwrap_or(id));
    }
}

/// Grow (`r > 0`) or shrink (`r < 0`) the alpha of a pixmap by `r` pixels (square structuring
/// element, separable max/min). Colour channels follow alpha (tinted afterwards anyway).
pub fn morph(p: &mut Pixmap, r: i32) {
    if r == 0 {
        return;
    }
    let grow = r > 0;
    let r = r.unsigned_abs().min(400) as usize;
    let (w, h) = (p.width() as usize, p.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let alpha: Vec<u8> = p.data().as_chunks::<4>().0.iter().map(|c| c[3]).collect();
    let mut scratch: [Vec<u8>; 3] = Default::default();
    // Shrinking treats outside as empty: the first and last `r` of each line go.
    let edges = |line: &mut [u8]| {
        if !grow {
            let n = line.len();
            for (i, v) in line.iter_mut().enumerate() {
                if i < r || i + r >= n {
                    *v = 0;
                }
            }
        }
    };
    let mut a1 = vec![0u8; alpha.len()];
    for (s, o) in alpha.chunks(w).zip(a1.chunks_mut(w)) {
        window_extremes(s, o, r, grow, &mut scratch);
        edges(o);
    }
    // Down the columns.
    let (mut col, mut out) = (vec![0u8; h], vec![0u8; h]);
    let mut a2 = vec![0u8; a1.len()];
    for x in 0..w {
        for (c, v) in col.iter_mut().zip(a1.iter().skip(x).step_by(w)) {
            *c = *v;
        }
        window_extremes(&col, &mut out, r, grow, &mut scratch);
        edges(&mut out);
        for (d, v) in a2.iter_mut().skip(x).step_by(w).zip(&out) {
            *d = *v;
        }
    }
    for (px, a) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(a2) {
        px.copy_from_slice(&[a, a, a, a]);
    }
}

/// Replace every pixel with `color` (non-premultiplied RGBA 0..1) at the pixel's alpha × color alpha.
pub fn tint(p: &mut Pixmap, color: [f32; 4]) {
    let [r, g, b, a] = color;
    for px in p.data_mut().as_chunks_mut::<4>().0 {
        let alpha = f32::from(px.get(3).copied().unwrap_or(0)) / 255.0 * a;
        let q = |c: f32| (c * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        px.copy_from_slice(&[q(r), q(g), q(b), (alpha * 255.0).round().clamp(0.0, 255.0) as u8]);
    }
}

/// What [`tint`] makes of each alpha: the premultiplied pixel of `color` at that coverage.
pub fn tints(color: [f32; 4]) -> [[u8; 4]; 256] {
    let [r, g, b, a] = color;
    let mut out = [[0u8; 4]; 256];
    for (i, px) in out.iter_mut().enumerate() {
        let alpha = i as f32 / 255.0 * a;
        let q = |c: f32| (c * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        *px = [q(r), q(g), q(b), (alpha * 255.0).round().clamp(0.0, 255.0) as u8];
    }
    out
}

/// `dst` from the alpha of `src`, tinted (see [`tints`]): `dst`'s pixel (0, 0) is `src`'s pixel
/// `at`; past `src`'s edges is empty.
pub fn copy_alpha(src: &Pixmap, dst: &mut Pixmap, at: (i32, i32), tints: &[[u8; 4]; 256]) {
    let (sw, sh, dw) = (i64::from(src.width()), i64::from(src.height()), dst.width() as usize);
    let s = src.data().as_chunks::<4>().0;
    for (y, row) in dst.data_mut().as_chunks_mut::<4>().0.chunks_mut(dw.max(1)).enumerate() {
        let sy = y as i64 + i64::from(at.1);
        for (x, px) in row.iter_mut().enumerate() {
            let sx = x as i64 + i64::from(at.0);
            let a = if (0..sw).contains(&sx) && (0..sh).contains(&sy) { s.get((sy * sw + sx) as usize).map_or(0, |p| p[3]) } else { 0 };
            *px = tints.get(usize::from(a)).copied().unwrap_or_default();
        }
    }
}

/// Steps between two samples of [`enlarge_alpha`] (a power of two: weights are whole numbers).
const LERP_STEPS: i64 = 256;

/// Where on a line of `len` samples position `at` lies: the sample before it and how far on to
/// the next it is, in [`LERP_STEPS`]; `None` further than a sample past either end.
fn lerp_at(at: f64, len: usize) -> Option<(i64, u32)> {
    // Rounded to a step first: positions a float's noise apart then weigh the same.
    let steps = (at * LERP_STEPS as f64).round();
    if !(steps.is_finite() && steps >= -(LERP_STEPS as f64) && steps <= (len as f64) * LERP_STEPS as f64) {
        return None;
    }
    let steps = steps as i64;
    Some((steps.div_euclid(LERP_STEPS), steps.rem_euclid(LERP_STEPS) as u32))
}

/// `dst` from the alpha of `src` drawn larger, between its samples (bilinear), tinted (see
/// [`tints`]): `dst`'s pixel (0, 0) lies at position `at` among `src`'s pixel centres and each
/// pixel on is `step` of a `src` pixel further. Past `src`'s edges is empty.
pub fn enlarge_alpha(src: &Pixmap, dst: &mut Pixmap, at: (f64, f64), step: f64, tints: &[[u8; 4]; 256]) {
    let (sw, sh, dw) = (src.width() as usize, src.height() as usize, dst.width() as usize);
    if sw == 0 || sh == 0 || dw == 0 {
        return;
    }
    let s = src.data().as_chunks::<4>().0;
    let cols: Vec<Option<(i64, u32)>> = (0..dw).map(|x| lerp_at(at.0 + x as f64 * step, sw)).collect();
    // One row of `src` between its samples, for every column of `dst`, in 1/256ths of 255.
    let line = |y: i64, out: &mut [u32]| {
        let row = usize::try_from(y).ok().filter(|y| *y < sh).and_then(|y| s.get(y * sw..(y + 1) * sw));
        let a = |x: i64| row.and_then(|r| usize::try_from(x).ok().and_then(|x| r.get(x))).map_or(0, |p| u32::from(p[3]));
        for (o, c) in out.iter_mut().zip(&cols) {
            *o = c.map_or(0, |(x, t)| a(x) * (LERP_STEPS as u32 - t) + a(x + 1) * t);
        }
    };
    let (mut top, mut bottom) = (vec![0u32; dw], vec![0u32; dw]);
    let mut held: Option<i64> = None;
    for (y, row) in dst.data_mut().as_chunks_mut::<4>().0.chunks_mut(dw).enumerate() {
        let Some((sy, t)) = lerp_at(at.1 + y as f64 * step, sh) else {
            row.fill([0; 4]);
            continue;
        };
        if held != Some(sy) {
            if held == Some(sy - 1) {
                std::mem::swap(&mut top, &mut bottom);
            } else {
                line(sy, &mut top);
            }
            line(sy + 1, &mut bottom);
            held = Some(sy);
        }
        let half = (LERP_STEPS * LERP_STEPS / 2) as u32;
        for ((px, a), b) in row.iter_mut().zip(&top).zip(&bottom) {
            let v = (a * (LERP_STEPS as u32 - t) + b * t + half) / (LERP_STEPS * LERP_STEPS) as u32;
            *px = tints.get(v.min(255) as usize).copied().unwrap_or_default();
        }
    }
}

/// Invert the alpha (premultiplied white with alpha 1-a): used for inner shadows.
pub fn invert_alpha(p: &mut Pixmap) {
    for px in p.data_mut().as_chunks_mut::<4>().0 {
        let a = 255 - px.get(3).copied().unwrap_or(0);
        px.copy_from_slice(&[a, a, a, a]);
    }
}

/// Multiply every pixel of `p` by the alpha of `m` (same size); `invert` uses 1-alpha.
pub fn mask_by(p: &mut Pixmap, m: &Pixmap, invert: bool) {
    for (px, mp) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(m.data().chunks_exact(4)) {
        let ma = u32::from(mp.get(3).copied().unwrap_or(0));
        let ma = if invert { 255 - ma } else { ma };
        for c in px.iter_mut() {
            *c = ((u32::from(*c) * ma + 127) / 255) as u8;
        }
    }
}

/// Hide the drop shadow `p` behind a layer that covers `cover` and draws `over` (alpha, times
/// `opacity`) on top of it, all the same size: a pixel keeps the part of the shadow outside the
/// cover, scaled up by what the layer lets through there. The layer's own pixel already shows its
/// share of a pixel along its edge, so cutting that share from the shadow as well would count the
/// edge twice: a light line where the edge lies over the shadow.
pub fn hide_behind(p: &mut Pixmap, cover: &Pixmap, over: &Pixmap, opacity: f32) {
    let alpha = |px: &[u8]| f32::from(px.get(3).copied().unwrap_or(0)) / 255.0;
    for ((px, c), o) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(cover.data().chunks_exact(4)).zip(over.data().chunks_exact(4)) {
        let through = 1.0 - alpha(o) * opacity;
        let keep = if through > 0.0 { ((1.0 - alpha(c)) / through).min(1.0) } else { 0.0 };
        for v in px.iter_mut() {
            *v = (f32::from(*v) * keep).round() as u8;
        }
    }
}

/// Call `f(dst_row, src_row, row, first_col)` for each row where `src`, with its top-left at `at`
/// on `dst`, overlaps it (premultiplied RGBA bytes of the overlapping columns; `row` and
/// `first_col` in `src`'s pixels). Nothing past either edge is visited.
pub(crate) fn overlap_rows(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, mut f: impl FnMut(&mut [u8], &[u8], i64, i64)) {
    let (dw, dh) = (i64::from(dst.width()), i64::from(dst.height()));
    let (sw, sh) = (i64::from(src.width()), i64::from(src.height()));
    let (ax, ay) = (i64::from(at.0), i64::from(at.1));
    let (c0, c1) = ((-ax).max(0), sw.min(dw - ax));
    let (r0, r1) = ((-ay).max(0), sh.min(dh - ay));
    if c1 <= c0 || r1 <= r0 {
        return;
    }
    let len = (c1 - c0) as usize * 4;
    let s = src.data();
    let d = dst.data_mut();
    for r in r0..r1 {
        let (si, di) = ((r * sw + c0) as usize * 4, ((r + ay) * dw + ax + c0) as usize * 4);
        if let (Some(sp), Some(dp)) = (s.get(si..si + len), d.get_mut(di..di + len)) {
            f(dp, sp, r, c0);
        }
    }
}

/// Composite `src` at `opacity` onto `dst` (top-left at `at`) with plus-darker (linear burn:
/// `max(0, backdrop + source - 1)`, through the W3C general compositing formula), which
/// tiny-skia lacks.
pub fn plus_darker(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32) {
    plus(dst, at, src, opacity, Plus::Darker);
}

/// Composite `src` at `opacity` onto `dst` (top-left at `at`) with plus-lighter as the reference
/// tool draws it: the premultiplied colours add up (`min(1, cb + cs)` on an opaque backdrop, the
/// source counted at its opacity) and the alphas combine as source-over does. tiny-skia's `Plus`
/// adds the alphas too, so a fill stack over a translucent one came out opaque; the W3C general
/// formula comes out darker where the sum saturates (a 60% `#444` over 80% grey: 0.92 instead of
/// 0.96). Both checked on renders of synthetic files.
pub fn plus_lighter(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32) {
    plus(dst, at, src, opacity, Plus::Lighter);
}

/// [`plus_lighter`] as Core Graphics documents its own (`R = MIN(1, S + D)`, colours and alpha
/// alike): the alphas add up too, so over a translucent backdrop the sum is brighter and more
/// opaque.
pub fn plus_lighter_adding_alpha(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32) {
    plus(dst, at, src, opacity, Plus::LighterAddingAlpha);
}

/// The blends [`plus`] draws.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plus {
    Darker,
    Lighter,
    LighterAddingAlpha,
}

/// Linear dodge (see [`plus_lighter`] and [`plus_lighter_adding_alpha`]) or burn (the general
/// formula, premultiplied: `cs (1 - ab) + cb (1 - as) + as ab B(Cb, Cs)`).
fn plus(dst: &mut Pixmap, at: (i32, i32), src: &Pixmap, opacity: f32, kind: Plus) {
    let o = if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 0.0 };
    overlap_rows(dst, at, src, |dp, sp, _, _| {
        for (d, s) in dp.chunks_exact_mut(4).zip(sp.chunks_exact(4)) {
            let f = |v: u8| f32::from(v) / 255.0;
            let sa = f(s[3]) * o;
            if sa <= 0.0 {
                continue;
            }
            let da = f(d[3]);
            let alpha = if kind == Plus::LighterAddingAlpha { (sa + da).min(1.0) } else { (sa + da - sa * da).clamp(0.0, 1.0) };
            for c in 0..3 {
                let (sc, dc) = (f(s[c]) * o, f(d[c]));
                let v = match kind {
                    Plus::Darker => sc * (1.0 - da) + dc * (1.0 - sa) + (sa * dc + da * sc - sa * da).max(0.0),
                    Plus::Lighter | Plus::LighterAddingAlpha => (sc + dc).min(alpha),
                };
                d[c] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            d[3] = (alpha * 255.0).round() as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blur as first written (one box pass at a time over the whole pixmap, bounds-checked
    /// byte by byte): the faster one must give the same bytes.
    fn reference_blur(p: &mut Pixmap, sigma: f64) {
        fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
            if r == 0 {
                dst.copy_from_slice(src);
                return;
            }
            let div = (2 * r + 1) as u32;
            for y in 0..h {
                let row = y * w * 4;
                let mut acc = [0u32; 4];
                for x in 0..=r.min(w.saturating_sub(1)) {
                    for c in 0..4 {
                        acc[c] += u32::from(src.get(row + x * 4 + c).copied().unwrap_or(0));
                    }
                }
                for x in 0..w {
                    for c in 0..4 {
                        if let Some(d) = dst.get_mut(row + x * 4 + c) {
                            *d = (acc[c] / div) as u8;
                        }
                    }
                    let add = x + r + 1;
                    if add < w {
                        for c in 0..4 {
                            acc[c] += u32::from(src.get(row + add * 4 + c).copied().unwrap_or(0));
                        }
                    }
                    if x >= r {
                        let sub = x - r;
                        for c in 0..4 {
                            acc[c] = acc[c].saturating_sub(u32::from(src.get(row + sub * 4 + c).copied().unwrap_or(0)));
                        }
                    }
                }
            }
        }
        fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
            for y in 0..h {
                for x in 0..w {
                    let (s, d) = ((y * w + x) * 4, (x * h + y) * 4);
                    dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                }
            }
        }
        if !(sigma.is_finite() && sigma > 0.3) {
            return;
        }
        let (w, h) = (p.width() as usize, p.height() as usize);
        let radii = box_sizes(sigma.min(MAX_SIGMA));
        let mut a = p.data().to_vec();
        let mut b = vec![0u8; a.len()];
        for r in radii {
            box_blur_h(&a, &mut b, w, h, r);
            std::mem::swap(&mut a, &mut b);
        }
        transpose(&a, &mut b, w, h);
        std::mem::swap(&mut a, &mut b);
        for r in radii {
            box_blur_h(&a, &mut b, h, w, r);
            std::mem::swap(&mut a, &mut b);
        }
        transpose(&a, &mut b, h, w);
        p.data_mut().copy_from_slice(&b);
    }

    /// The spread as first written (every pixel looks at its whole window).
    fn reference_morph(p: &mut Pixmap, r: i32) {
        if r == 0 {
            return;
        }
        let grow = r > 0;
        let r = r.unsigned_abs().min(400) as usize;
        let (w, h) = (p.width() as usize, p.height() as usize);
        let alpha: Vec<u8> = p.data().chunks(4).map(|c| c[3]).collect();
        let pick = |v: u8, s: u8| if grow { v.max(s) } else { v.min(s) };
        let mut a1 = vec![0u8; alpha.len()];
        for y in 0..h {
            for x in 0..w {
                let mut v: u8 = if grow { 0 } else { 255 };
                for k in x.saturating_sub(r)..=(x + r).min(w - 1) {
                    v = pick(v, alpha[y * w + k]);
                }
                a1[y * w + x] = if !grow && (x < r || x + r >= w) { 0 } else { v };
            }
        }
        let mut a2 = vec![0u8; a1.len()];
        for x in 0..w {
            for y in 0..h {
                let mut v: u8 = if grow { 0 } else { 255 };
                for k in y.saturating_sub(r)..=(y + r).min(h - 1) {
                    v = pick(v, a1[k * w + x]);
                }
                a2[y * w + x] = if !grow && (y < r || y + r >= h) { 0 } else { v };
            }
        }
        for (px, a) in p.data_mut().chunks_mut(4).zip(a2) {
            px.copy_from_slice(&[a, a, a, a]);
        }
    }

    /// A `w` × `h` pixmap of premultiplied noise in a few rectangles, transparent elsewhere (whole
    /// transparent rows and columns, as layers have around their content).
    fn noise(w: u32, h: u32, seed: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap();
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        let (wu, hu) = (w as usize, h as usize);
        for (x0, y0, x1, y1) in [(wu / 8, hu / 6, wu / 2, hu / 2), (wu / 3, hu / 2, wu.saturating_sub(3), hu * 5 / 6), (0, 0, 2, hu)] {
            for y in y0..y1.min(hu) {
                for x in x0..x1.min(wu) {
                    let a = (next() % 256) as u8;
                    let c = |v: u32| ((v % 256) * u32::from(a) / 255) as u8;
                    let i = (y * wu + x) * 4;
                    p.data_mut()[i..i + 4].copy_from_slice(&[c(next()), c(next()), c(next()), a]);
                }
            }
        }
        p
    }

    #[test]
    fn blur_matches_the_reference_bytes() {
        // Small (one thread), wide, tall and large enough to blur in parallel.
        for (i, (w, h)) in [(1, 1), (7, 3), (40, 31), (301, 17), (13, 290), (300, 230)].into_iter().enumerate() {
            for sigma in [0.2, 0.5, 1.0, 2.5, 7.3, 24.0, 160.0, 5000.0] {
                let mut fast = noise(w, h, i as u32 + 1);
                let mut slow = fast.clone();
                blur(&mut fast, sigma);
                reference_blur(&mut slow, sigma);
                assert!(fast.data() == slow.data(), "{w}×{h} sigma {sigma}");
            }
        }
    }

    /// On a rayon pool thread (a band of a parallel render) the blur stays on that thread and
    /// gives the same bytes.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn blur_on_a_pool_thread_matches_the_reference_bytes() {
        let (fast, slow) = rayon::join(
            || {
                assert!(rayon::current_thread_index().is_some());
                let mut p = noise(300, 230, 3);
                blur(&mut p, 9.5);
                p
            },
            || {
                let mut p = noise(300, 230, 3);
                reference_blur(&mut p, 9.5);
                p
            },
        );
        assert!(fast.data() == slow.data());
    }

    #[test]
    fn morph_matches_the_reference_bytes() {
        for (i, (w, h)) in [(1, 1), (5, 9), (40, 31), (301, 17), (13, 290), (300, 230)].into_iter().enumerate() {
            for r in [-500, -40, -6, -2, -1, 1, 2, 5, 33, 400, 1000] {
                let mut fast = noise(w, h, i as u32 + 7);
                let mut slow = fast.clone();
                morph(&mut fast, r);
                reference_morph(&mut slow, r);
                assert!(fast.data() == slow.data(), "{w}×{h} r {r}");
            }
        }
    }

    /// Blur timings, the best of several runs: in parallel (a full render's blur) and on one
    /// thread (a band of a parallel render, the browser). Run in release:
    /// `cargo test --release -p figcraft-render --lib blur_timings -- --ignored --nocapture`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[ignore = "timing: run in release with --ignored --nocapture"]
    fn blur_timings() {
        let one = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
        let best = |src: &Pixmap, sigma: f64, runs: u32, on_one: bool| {
            (0..runs)
                .map(|_| {
                    let mut p = src.clone();
                    let t = std::time::Instant::now();
                    if on_one {
                        one.install(|| blur(&mut p, sigma));
                    } else {
                        blur(&mut p, sigma);
                    }
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .fold(f64::MAX, f64::min)
        };
        println!("| pixmap | sigma | parallel ms | one thread ms |\n|---|---:|---:|---:|");
        for (w, h, sigma) in [(1700u32, 1200u32, 48.0), (1700, 1200, 12.0), (600, 400, 6.0)] {
            let src = noise(w, h, 5);
            println!("| {w} × {h} | {sigma} | {:.2} | {:.2} |", best(&src, sigma, 15, false), best(&src, sigma, 5, true));
        }
    }

    /// The multiply and shift give every quotient a box's sums can have, for every box width up
    /// to 4,001 pixels (radius 2,000) and for the widest ones.
    #[test]
    fn division_by_a_box_width_is_exact() {
        let widths = (1..=4001u32).step_by(2).chain([65_535, 1_000_001, 2_000_001, (1 << 23) - 1, 1 << 23]);
        for d in widths {
            let by = ByWidth::new(d).unwrap();
            let sums: Box<dyn Iterator<Item = u32>> = if d <= 4001 {
                Box::new(0..=255 * d)
            } else {
                Box::new((0..=255u32).flat_map(move |q| [q * d, (q * d).saturating_sub(1), q * d + d - 1]).filter(move |s| *s <= 255 * d))
            };
            for s in sums {
                assert_eq!(u32::from(by.of(s)), s / d, "{s} / {d}");
            }
        }
        assert!(ByWidth::new((1 << 23) + 1).is_none());
        assert!(ByWidth::new(0).is_none());
    }

    #[test]
    fn blur_spreads_and_conserves() {
        let mut p = Pixmap::new(64, 64).unwrap();
        let i = (32 * 64 + 32) * 4;
        p.data_mut()[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        let before: u32 = p.data().iter().map(|v| u32::from(*v)).sum();
        blur(&mut p, 3.0);
        let after: u32 = p.data().iter().map(|v| u32::from(*v)).sum();
        assert!(p.data()[i + 3] < 255);
        // Integer rounding loses a little.
        assert!(after <= before && after > 0, "{before} {after}");
    }

    #[test]
    fn morph_grows() {
        let mut p = Pixmap::new(20, 20).unwrap();
        let i = (10 * 20 + 10) * 4;
        p.data_mut()[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        morph(&mut p, 2);
        let count = p.data().as_chunks::<4>().0.iter().filter(|c| c[3] == 255).count();
        assert_eq!(count, 25);
        morph(&mut p, -2);
        let count = p.data().as_chunks::<4>().0.iter().filter(|c| c[3] == 255).count();
        assert_eq!(count, 1);
    }

    #[test]
    fn box_sizes_sane() {
        for s in [0.5, 1.0, 4.0, 50.0] {
            let b = box_sizes(s);
            assert!(b.iter().all(|r| *r < 1000));
        }
    }
}
